# 조사 02. 쿠폰 발송 인프라 (SMS·MMS·알림톡)

> 기준일 2026-12-15 · 서브 에이전트 조사 결과
> 공식 페이지 원문을 직접 열지 못하고 검색 요약으로 확인한 내용이다. **단가는 계약 전에 다시 확인해야 한다.**

## 1. 사업자 비교 (건당, VAT 별도)

| 사업자 | SMS / LMS / MMS | 알림톡 | 인증 | 발송 결과 수신 |
|---|---|---|---|---|
| **솔라피** | 18 / 45 / 110원(구간 할인) | 13원 | REST, HMAC-SHA256 | **웹훅** |
| 알리고 | 8.4 / 25.9 / 60원 (2차 자료) | 미확인 | REST(form), API Key | 조회 API |
| NHN Cloud | 계산기로만 확인 가능 | 미확인 | REST, X-Secret-Key | 폴링 |
| 네이버 SENS | 미확인 | 미확인 (SMS 대체발송 지원) | REST, HMAC 서명 | 폴링 |
| 참고: LG U+ 메시지허브 | 12.1 / 36.3 / 104.5원 (VAT 포함) | 9.35원 | – | – |

**권장**: 솔라피를 1순위로 한다. HMAC REST, 웹훅, 알림톡 실패 시 문자 자동 대체발송이 모두 문서로 확인된다. Rust에서는 `reqwest`와 `hmac`/`sha2`로 직접 구현한다. 비용 협상용으로 알리고에도 견적을 받는다.

## 2. 알림톡 vs 문자

- **2026-01부터** 쿠폰 관련 알림톡은 거래·계약에 따른 지급과 사용·소멸 안내만 허용된다. 판촉성 메시지는 브랜드 메시지로 보내야 한다.
- **2026-11부터** 고객이 한 번 신청하면 한 번만 발송하는 것이 원칙이다. 템플릿은 사전 심사를 받아야 한다.
- 알림톡 이미지는 **고정 이미지 1장**만 넣을 수 있다. 그래서 고객마다 다른 바코드는 넣기 어렵고, **쿠폰번호를 변수로 넣고 버튼으로 쿠폰 조회 링크를 연결**하는 방식이 현실적이다.
- 알림톡이 실패하면 LMS로 자동 대체발송된다. 이때 알림톡 요금은 환불되고 문자 요금이 청구된다.

## 3. 바코드 MMS와 쿠폰 링크

- **MMS 이미지 규격**: JPG, 300KB 이하, 약 1000px 이하면 모든 사업자에서 안전하다.
- **바코드**: Code128 바코드에 쿠폰번호, 유효기간, 사용처를 합쳐 서버에서 이미지로 렌더링한다.
- **쿠폰번호**: 12자리 숫자가 관행이다. 추측할 수 없는 난수에 체크디지트를 붙인다.
- **쿠폰 조회 링크**: 자사 도메인에 추측 불가능한 토큰을 붙여 만든다. 공용 단축 URL은 스팸 필터에 걸릴 위험이 있어 피한다.

## 4. 법·제도

- **발신번호 사전등록제**(전기통신사업법 제84조의2): 등록하지 않은 번호로 보내면 차단된다. 등록에는 가입증명원과 사업자등록증이 필요하다.
- **정보통신망법 제50조**
  - 광고성 문자에는 (광고) 표기와 수신거부 방법을 넣어야 하고, 21시~08시에는 보낼 수 없다.
  - 쿠폰 전달은 거래 정보라서 광고가 아니다. 대신 **홍보 문구를 섞으면 안 된다**.
- **2026년 스팸 규제 강화**: 대량문자 전송자격인증제가 시행됐고, 문자사업자 등록 요건이 강화됐으며, 과징금은 최대 매출의 6%다. → 인증을 받은 대형 중계사를 쓴다.

## 5. 운영 설계 권장

1. **중복 발송 방지**: 쿠폰 ID로 멱등키를 만들어 UNIQUE로 저장하고, outbox 패턴으로 발송 요청을 한 번만 기록한다.
2. **발송 결과 확인**: API가 "접수 성공"을 돌려줘도 고객에게 도착했다는 뜻은 아니다.
   - 최종 결과는 웹훅으로 받는다. 웹훅에는 즉시 2xx로 응답하고, 실제 처리는 큐에서 한다.
   - 결과가 오지 않으면 폴링으로 보정한다.
3. **재시도**: 네트워크 오류와 5xx만 지수 백오프로 최대 3회 재시도한다. 번호 오류 같은 영구 실패는 재시도하지 않는다.
4. **고객 재발송**: 쿠폰당 하루 3회, 누적 5회로 제한한다(관행 추정). 같은 쿠폰번호로 다시 보낸다.
5. **채널 구성**: 알림톡(쿠폰번호와 조회 링크)을 기본으로 보내고, 실패하면 LMS로 대체한다. 바코드 이미지가 꼭 필요할 때만 MMS를 쓴다. MMS는 LMS의 약 2.5배 비용이다.

## 출처

- https://solapi.com/pricing
- https://solapi.com/developers/api/authentication-api-key
- https://www.solapi.com/developers/api/webhook
- https://solapi.com/developers/api/messages-disablesms
- https://solapi.com/guides/senderid
- https://docs.nhncloud.com/en/Notification/SMS/en/api-guide/
- https://api.ncloud-docs.com/docs/sens-overview
- https://api.ncloud-docs.com/docs/sens-sms-attachment-create
- https://www.lguplus.com/biz/all/solution/messaging/message-hub/B000000104
- https://kakaobusiness.gitbook.io/main/ad/infotalk/audit
- https://blog.bizgo.io/howto/alimtalk-audit-commerce-guide/
- https://blog.bizgo.io/howto/kakaotalk-alimtalk-fallback-guide/
- https://blog.bizgo.io/inside/message-delivery-report-webhook-polling/
- https://blog.bizgo.io/trend/sms-business-registration-requirements/
- https://blog.bizgo.io/trend/telecom-business-act-amendment-spam-penalty/
- https://kmong.com/gig/740331 (알리고 단가, 2차 자료)
