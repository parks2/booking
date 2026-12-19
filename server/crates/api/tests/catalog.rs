use api::{router, AppState, Config};
use axum::{body::Body, http::Request};
use http_body_util::BodyExt;
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt;

fn state(pool: &PgPool) -> AppState {
    let ctx = infra::Ctx::new(
        pool.clone(),
        infra::crypto::Crypto::for_tests(),
        integrations::Integrations::mock(),
        Default::default(),
    );
    AppState::new(
        ctx,
        api::auth::Jwt::new(b"test-secret-test-secret-test-secret"),
    )
}

const SEED: &str = include_str!("../../../seeds/dev.sql");

async fn get(pool: &PgPool, uri: &str) -> (u16, Value) {
    let app = router(state(pool), &Config::default());
    let res = app
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status().as_u16();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn seed(pool: &PgPool) {
    sqlx::raw_sql(SEED).execute(pool).await.unwrap();
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn home_lists_categories_and_curations(pool: PgPool) {
    seed(&pool).await;
    let (status, body) = get(&pool, "/api/v1/home").await;
    assert_eq!(status, 200);
    assert_eq!(body["categories"].as_array().unwrap().len(), 3);
    let curations = body["curations"].as_array().unwrap();
    assert_eq!(curations[0]["code"], "weekend");
    let first = &curations[0]["items"][0];
    assert_eq!(first["brand"], "속초 서핑 스쿨");
    assert_eq!(first["salePrice"], 45000);
    assert_eq!(first["discountPercent"], 25);
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn product_list_filters_and_paginates(pool: PgPool) {
    seed(&pool).await;
    let (_, all) = get(&pool, "/api/v1/products?limit=2").await;
    assert_eq!(all["items"].as_array().unwrap().len(), 2);
    let cursor = all["nextCursor"].as_str().expect("has next page");
    let (_, p2) = get(&pool, &format!("/api/v1/products?limit=2&cursor={cursor}")).await;
    let (_, p3) = get(
        &pool,
        &format!(
            "/api/v1/products?limit=2&cursor={}",
            p2["nextCursor"].as_str().unwrap()
        ),
    )
    .await;
    assert_eq!(p3["items"].as_array().unwrap().len(), 2); // 시드 6개
    assert!(p3["nextCursor"].is_null());

    let (_, leisure) = get(&pool, "/api/v1/products?category=leisure").await;
    assert_eq!(leisure["items"].as_array().unwrap().len(), 2);
    let (_, search) = get(&pool, "/api/v1/products?q=%EC%B9%B4%EC%95%BD").await; // 카약
    assert_eq!(search["items"][0]["brand"], "협재 카약 클럽");
    let (_, wild) = get(&pool, "/api/v1/products?q=%25").await; // '%'는 와일드카드가 아니다
    assert_eq!(wild["items"].as_array().unwrap().len(), 0);

    let (status, err) = get(&pool, "/api/v1/products?cursor=nope").await;
    assert_eq!(status, 400);
    assert_eq!(err["code"], "INVALID_CURSOR");
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn product_detail_hides_paused_products(pool: PgPool) {
    seed(&pool).await;
    let id = "01940000-0000-7000-8004-000000000001";
    let (status, body) = get(&pool, &format!("/api/v1/products/{id}")).await;
    assert_eq!(status, 200);
    assert_eq!(body["merchant"]["name"], "속초 서핑 스쿨");
    assert_eq!(body["soldOut"], false);
    assert_eq!(body["maxPerOrder"], 10);

    sqlx::query("UPDATE products SET status = 'paused' WHERE id = $1::uuid")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let (status, body) = get(&pool, &format!("/api/v1/products/{id}")).await;
    assert_eq!(status, 404);
    assert_eq!(body["code"], "NOT_FOUND");
    let (status, _) = get(&pool, "/api/v1/products/not-a-uuid").await;
    assert_eq!(status, 404);
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn healthz_and_openapi(pool: PgPool) {
    let app = router(state(&pool), &Config::default());
    let res = app
        .oneshot(Request::get("/healthz").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    assert!(res.headers().contains_key("x-request-id"));
    let (status, spec) = get(&pool, "/api/openapi.json").await;
    assert_eq!(status, 200);
    assert!(spec["paths"]["/api/v1/products/{id}"].is_object());
}

/// 객체 저장소에 올린 이미지: API는 키 대신 공개 주소를 내보내고, 로컬 저장소면 `/files/{key}`로 내려준다
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn product_images_use_storage_urls(pool: PgPool) {
    use infra::process::media::{upload_product_image, Slot};
    seed(&pool).await;
    let st = state(&pool);
    let id = uuid::Uuid::parse_str("01940000-0000-7000-8004-000000000001").unwrap();
    let mut png = Vec::new();
    image::DynamicImage::new_rgb8(800, 600)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let main = upload_product_image(&st.ctx, id, Slot::Main, png.clone())
        .await
        .unwrap();
    let extra = upload_product_image(&st.ctx, id, Slot::Gallery, png)
        .await
        .unwrap();
    // 추가 이미지는 상세를 저장해야 붙는다 (여기서는 바로 넣는다)
    sqlx::query("UPDATE products SET gallery = jsonb_build_array($2::text) WHERE id = $1")
        .bind(id)
        .bind(&extra.key)
        .execute(&pool)
        .await
        .unwrap();
    assert!(main.key.starts_with(&format!("products/{id}/main/")) && main.key.ends_with(".png"));

    let call = |uri: String| {
        let app = router(st.clone(), &Config::default());
        async move {
            let res = app
                .oneshot(Request::get(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = res.status().as_u16();
            let ct = res
                .headers()
                .get("content-type")
                .map(|v| v.to_str().unwrap().to_string());
            let bytes = res.into_body().collect().await.unwrap().to_bytes();
            (status, ct, bytes)
        }
    };
    let (_, _, body) = call(format!("/api/v1/products/{id}")).await;
    let p: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(p["imageUrl"], format!("/files/{}", main.key));
    assert_eq!(p["gallery"][0], format!("/files/{}", extra.key));
    let (_, _, body) = call("/api/v1/products?category=leisure".into()).await;
    let list: Value = serde_json::from_slice(&body).unwrap();
    assert!(list["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["imageUrl"] == p["imageUrl"]));
    // 아직 sample:// 인 상품은 그대로
    let (_, _, body) = call("/api/v1/products/01940000-0000-7000-8004-000000000002".into()).await;
    let other: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(other["imageUrl"], "sample://kayak");

    let (status, ct, bytes) = call(format!("/files/{}", main.key)).await;
    assert_eq!((status, ct.as_deref()), (200, Some("image/png")));
    assert_eq!(&bytes[..4], b"\x89PNG");
    assert_eq!(call("/files/products/nope.png".into()).await.0, 404);
    assert_eq!(call("/files/../etc/passwd".into()).await.0, 404);
}
