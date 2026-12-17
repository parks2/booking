//! OpenAPI 스펙 (ADR-08). `api openapi` 명령으로 파일로 뽑아 TS 클라이언트 타입을 만든다.
use utoipa::OpenApi;

#[derive(OpenApi)]
#[openapi(
    info(title = "여기선물 API", version = "0.1.0"),
    paths(
        crate::catalog::home,
        crate::catalog::categories,
        crate::catalog::curation,
        crate::catalog::list_products,
        crate::catalog::product,
    ),
    components(schemas(crate::error::Problem)),
    tags((name = "catalog", description = "전시"))
)]
pub struct ApiDoc;

pub fn spec() -> utoipa::openapi::OpenApi {
    ApiDoc::openapi()
}
