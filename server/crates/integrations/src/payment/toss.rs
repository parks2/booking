//! 토스페이먼츠 결제 API v1 (https://docs.tosspayments.com/reference)
use super::*;
use crate::http::{client, json_or_error, transport_error};
use crate::IntegrationError;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::time::Duration;

const PROVIDER: &str = "tosspayments";

pub struct TossPayments {
    base_url: String,
    auth: String,
    http: reqwest::Client,
}

impl TossPayments {
    /// `secret_key`: 시크릿 키 (test_sk_… / live_sk_…). 저장소에 두지 않고 환경 변수·시크릿 매니저로 받는다
    pub fn new(base_url: impl Into<String>, secret_key: &str) -> Self {
        TossPayments {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            auth: format!("Basic {}", STANDARD.encode(format!("{secret_key}:"))),
            // 승인은 카드사까지 다녀와서 느릴 수 있다. 넘기면 Unknown → 조회로 확인
            http: client(Duration::from_secs(30)),
        }
    }

    fn parse(v: &Value) -> Result<PaymentResult> {
        let s = |k: &str| v.get(k).and_then(Value::as_str);
        let status = match s("status") {
            Some("DONE") => PaymentStatus::Done,
            Some("PARTIAL_CANCELED") => PaymentStatus::PartiallyCancelled,
            Some("CANCELED") => PaymentStatus::Cancelled,
            Some("ABORTED" | "EXPIRED") => PaymentStatus::Failed,
            Some("READY" | "IN_PROGRESS" | "WAITING_FOR_DEPOSIT") => PaymentStatus::Pending,
            other => {
                return Err(IntegrationError::permanent(
                    PROVIDER,
                    "UNEXPECTED_STATUS",
                    format!("알 수 없는 결제 상태: {other:?}"),
                ))
            }
        };
        Ok(PaymentResult {
            payment_key: s("paymentKey").unwrap_or_default().to_string(),
            order_no: s("orderId").unwrap_or_default().to_string(),
            status,
            total_amount: v.get("totalAmount").and_then(Value::as_i64).unwrap_or(0),
            balance_amount: v.get("balanceAmount").and_then(Value::as_i64).unwrap_or(0),
            method: s("method").map(str::to_string),
            approved_at: s("approvedAt")
                .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
                .map(|t| t.with_timezone(&Utc)),
            raw: v.clone(),
        })
    }
}

#[async_trait]
impl PaymentGateway for TossPayments {
    fn info(&self) -> AdapterInfo {
        AdapterInfo {
            provider: PROVIDER,
            api_version: "v1",
        }
    }

    async fn confirm(&self, req: &ConfirmRequest) -> Result<PaymentResult> {
        let res = self
            .http
            .post(format!("{}/v1/payments/confirm", self.base_url))
            .header("Authorization", &self.auth)
            .header("Idempotency-Key", &req.idempotency_key)
            .json(&json!({ "paymentKey": req.payment_key, "orderId": req.order_no, "amount": req.amount }))
            .send()
            .await
            .map_err(|e| transport_error(PROVIDER, e))?;
        let v = json_or_error(PROVIDER, res).await?;
        Self::parse(&v)
    }

    async fn find_by_order(&self, order_no: &str) -> Result<Option<PaymentResult>> {
        let res = self
            .http
            .get(format!("{}/v1/payments/orders/{}", self.base_url, order_no))
            .header("Authorization", &self.auth)
            .send()
            .await
            .map_err(|e| transport_error(PROVIDER, e))?;
        match json_or_error(PROVIDER, res).await {
            Ok(v) => Self::parse(&v).map(Some),
            Err(e) if e.code == "NOT_FOUND_PAYMENT" || e.code == "NOT_FOUND_PAYMENT_SESSION" => {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    async fn cancel(&self, req: &CancelRequest) -> Result<CancelResult> {
        let res = self
            .http
            .post(format!(
                "{}/v1/payments/{}/cancel",
                self.base_url, req.payment_key
            ))
            .header("Authorization", &self.auth)
            .header("Idempotency-Key", &req.idempotency_key)
            .json(&json!({ "cancelReason": req.reason, "cancelAmount": req.amount }))
            .send()
            .await
            .map_err(|e| transport_error(PROVIDER, e))?;
        let v = json_or_error(PROVIDER, res).await?;
        let last = v
            .get("cancels")
            .and_then(Value::as_array)
            .and_then(|a| a.last())
            .cloned()
            .unwrap_or(Value::Null);
        Ok(CancelResult {
            transaction_key: last
                .get("transactionKey")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            cancelled_amount: last
                .get("cancelAmount")
                .and_then(Value::as_i64)
                .unwrap_or(req.amount),
            balance_amount: v.get("balanceAmount").and_then(Value::as_i64).unwrap_or(0),
            raw: v,
        })
    }
}
