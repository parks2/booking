use anyhow::Context;
use api::{auth::Jwt, router, AppState, Config};
use infra::{crypto::Crypto, process::Settings, Ctx};
use integrations::Integrations;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // `api openapi` → 스펙을 stdout으로 (DB 없이 동작)
    if std::env::args().nth(1).as_deref() == Some("openapi") {
        println!("{}", api::openapi::spec().to_pretty_json()?);
        return Ok(());
    }

    let json_logs = std::env::var("LOG_FORMAT").as_deref() == Ok("json");
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,tower_http=info"));
    if json_logs {
        tracing_subscriber::fmt()
            .json()
            .with_env_filter(filter)
            .init();
    } else {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }

    let app_env = infra::env::check()?;
    tracing::info!(?app_env, "실행 환경");
    let database_url =
        std::env::var("DATABASE_URL").context("DATABASE_URL 환경 변수가 필요해요")?;
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8080);
    let config = Config {
        cors_origins: std::env::var("CORS_ORIGINS")
            .unwrap_or_else(|_| "http://localhost:5173".into())
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        hsts: app_env != infra::env::AppEnv::Local,
        metrics_token: match std::env::var("METRICS_TOKEN") {
            Ok(t) if t.len() >= 32 => Some(t),
            Ok(_) => anyhow::bail!("METRICS_TOKEN은 32자 이상이어야 해요"),
            Err(_) => None,
        },
    };

    let pool = infra::db::connect(&database_url).await?;
    // `api migrate` — 마이그레이션만 하고 끝낸다 (배포 때 한 번, RUN_MIGRATIONS=false 와 함께)
    if std::env::args().nth(1).as_deref() == Some("migrate") {
        infra::db::migrate(&pool).await?;
        tracing::info!("migrations applied");
        return Ok(());
    }
    if std::env::var("RUN_MIGRATIONS").as_deref() != Ok("false") {
        infra::db::migrate(&pool).await?;
    }

    let ext = Integrations::from_env()?;
    tracing::info!(
        payments = ext.payments.info().provider,
        messaging = ext.messenger.info().provider,
        "integrations"
    );
    let ctx = Ctx::new(pool, Crypto::from_env()?, ext, Settings::from_env());

    // `api media upload <상품 ID> <main|mms> <파일>` — 대표·MMS 이미지 올리기 (추가·상세 이미지는 어드민 상세 편집에서)
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("media") {
        return media_command(&ctx, &args[1..]).await;
    }
    // `api admin create <이메일> <super|ops|cs|finance|viewer>` — 운영자 만들기 (첫 관리자)
    if args.first().map(String::as_str) == Some("admin") {
        return admin_command(&ctx, &args[1..]).await;
    }
    let hops: usize = std::env::var("TRUSTED_PROXY_HOPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let app = router(
        AppState::new(ctx, Jwt::from_env()?).with_trusted_proxy_hops(hops),
        &config,
    );
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    tracing::info!(port, "api listening");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await?;
    Ok(())
}

async fn media_command(ctx: &Ctx, args: &[String]) -> anyhow::Result<()> {
    use infra::process::media::{upload_product_image, Slot};
    if args.first().map(String::as_str) == Some("migrate") {
        return media_migrate(ctx, &args[1..]).await;
    }
    let usage = "사용법: api media upload <상품 ID> <main|mms> <파일>  |  api media migrate <로컬 폴더> [--from-url /files] [--dry-run]";
    let [cmd, id, slot, file] = args else {
        anyhow::bail!(usage);
    };
    anyhow::ensure!(cmd == "upload", usage);
    let id = uuid::Uuid::parse_str(id).context("상품 ID 형식")?;
    let slot = Slot::parse(slot)
        .filter(|s| matches!(s, Slot::Main | Slot::Mms))
        .context(usage)?;
    let bytes = std::fs::read(file).with_context(|| format!("{file} 읽기"))?;
    let up = upload_product_image(ctx, id, slot, bytes)
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    println!("{}", serde_json::to_string_pretty(&up)?);
    Ok(())
}

/// `api media migrate <로컬 폴더> [--from-url <옛 공개 주소>] [--dry-run]`
/// 로컬 저장소 파일을 지금 설정된 저장소(STORAGE_PROVIDER=s3)로 같은 키로 옮기고, 약관 원문 주소를 고친다
async fn media_migrate(ctx: &Ctx, args: &[String]) -> anyhow::Result<()> {
    use infra::process::media_migrate::{copy_dir, rewrite_term_urls};
    let usage = "사용법: api media migrate <로컬 폴더> [--from-url /files] [--dry-run]";
    let mut dir = None;
    let mut from_url = None;
    let mut dry_run = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--dry-run" => dry_run = true,
            "--from-url" => from_url = Some(it.next().context(usage)?.clone()),
            _ if dir.is_none() => dir = Some(std::path::PathBuf::from(a)),
            _ => anyhow::bail!(usage),
        }
    }
    let dir = dir.context(usage)?;
    anyhow::ensure!(dir.is_dir(), "{} 폴더가 없어요", dir.display());
    let store = ctx.ext.storage.as_ref();
    anyhow::ensure!(
        !matches!(store.info().provider, "local" | "memory"),
        "옮겨 갈 저장소가 {}예요. STORAGE_PROVIDER=s3 와 S3_* 환경 변수를 정하고 실행해 주세요",
        store.info().provider
    );
    let mut report = copy_dir(&dir, store, dry_run).await?;
    if let Some(old) = from_url {
        report.terms_rewritten = rewrite_term_urls(&ctx.pool, &old, store, dry_run).await?;
    }
    println!("{}", serde_json::to_string_pretty(&report)?);
    eprintln!(
        "{}옮김 {} · 이미 있음 {} · 충돌 {} · 건너뜀 {} · 약관 주소 {}",
        if dry_run { "(미리 보기) " } else { "" },
        report.copied.len(),
        report.already.len(),
        report.conflicts.len(),
        report.skipped.len(),
        report.terms_rewritten
    );
    anyhow::ensure!(
        report.conflicts.is_empty(),
        "같은 키에 다른 내용이 있어요. 확인 후 다시 실행해 주세요"
    );
    Ok(())
}

async fn admin_command(ctx: &Ctx, args: &[String]) -> anyhow::Result<()> {
    use infra::process::admin_auth::{create_admin, Role};
    let usage = "사용법: api admin create <이메일> <super|ops|cs|finance|viewer>";
    let [cmd, email, role] = args else {
        anyhow::bail!(usage);
    };
    anyhow::ensure!(cmd == "create", usage);
    let role = Role::parse(role).context(usage)?;
    let n = create_admin(ctx, email, role)
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    // 비밀번호·TOTP 비밀값은 지금 한 번만 보여 준다 (DB에는 해시·암호문만)
    println!("운영자 {} ({})", n.user.email, role.as_str());
    println!("임시 비밀번호: {}", n.password);
    println!("TOTP 비밀값:   {}", n.totp_secret);
    println!("인증 앱 등록:  {}", n.otpauth_uri);
    Ok(())
}
