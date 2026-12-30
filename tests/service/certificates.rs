use super::*;

fn fixture() -> (tempfile::TempDir, std::path::PathBuf, ServerConfig, Renewal) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.cache/tests/service-maintenance");
    std::fs::create_dir_all(&root).unwrap();
    let directory = tempfile::tempdir_in(root).unwrap();
    let path = operations::initialize(
        directory.path(),
        "127.0.0.1",
        10443,
        "maintenance",
        "eth0",
        "192.168.1.0/24",
    )
    .unwrap();
    let mut config = operations::load(&path).unwrap();
    config.site.origin = "https://remote.example:10443".into();
    config.site.ca.clear();
    deployment::write_config(&path, &config).unwrap();
    let renewal = Renewal {
        domain: "remote.example".into(),
        email: "admin@example.com".into(),
        dns_hook: std::env::current_exe().unwrap(),
        staging: true,
        certificate_sha256: crypto::hash(std::fs::read(&config.tls_certificate).unwrap()),
    };
    (directory, path, config, renewal)
}

#[test]
fn reuse_requires_the_issued_environment_domain_and_certificate() {
    let (_directory, _path, config, previous) = fixture();
    let mut requested: Renewal =
        serde_json::from_value(serde_json::to_value(&previous).unwrap()).unwrap();
    assert!(reusable_certificate(&config, Some(&previous), &requested));
    requested.staging = false;
    assert!(!reusable_certificate(&config, Some(&previous), &requested));
    requested.staging = true;
    requested.domain = "other.example".into();
    assert!(!reusable_certificate(&config, Some(&previous), &requested));
    assert!(!reusable_certificate(&config, None, &previous));

    let replacement = rcgen::generate_simple_self_signed(vec!["remote.example".into()]).unwrap();
    std::fs::write(&config.tls_certificate, replacement.cert.pem()).unwrap();
    assert!(!reusable_certificate(&config, Some(&previous), &previous));
}

#[test]
fn reuse_requires_the_matching_private_key() {
    let (_directory, _path, config, previous) = fixture();
    let key = std::fs::read(&config.tls_key).unwrap();
    std::fs::remove_file(&config.tls_key).unwrap();
    assert!(!reusable_certificate(&config, Some(&previous), &previous));

    let replacement = rcgen::generate_simple_self_signed(vec!["remote.example".into()]).unwrap();
    std::fs::write(&config.tls_key, replacement.signing_key.serialize_pem()).unwrap();
    assert!(!reusable_certificate(&config, Some(&previous), &previous));

    std::fs::write(&config.tls_key, key).unwrap();
    assert!(reusable_certificate(&config, Some(&previous), &previous));
}

#[tokio::test]
async fn failed_production_switch_preserves_the_staging_renewal() {
    let (directory, path, config, previous) = fixture();
    let renewal_path = directory.path().join("acme-renewal.json");
    let bytes = serde_json::to_vec(&previous).unwrap();
    netgo_platform::vault::atomic_write(&renewal_path, &bytes).unwrap();
    // Fail locally before any provider access if production issuance is attempted.
    std::fs::write(
        directory.path().join("acme-account.json"),
        b"invalid account",
    )
    .unwrap();
    assert!(
        provision(
            &path,
            &previous.domain,
            &previous.email,
            &previous.dns_hook,
            false,
            true
        )
        .await
        .is_err()
    );
    assert_eq!(std::fs::read(renewal_path).unwrap(), bytes);
    let current = operations::load(&path).unwrap();
    assert_eq!(current.site.config_revision, config.site.config_revision);
    assert_eq!(current.tls_certificate, config.tls_certificate);
}

#[test]
fn hook_fixture() {
    match std::env::var("NETGO_ACME_HOOK_FIXTURE").as_deref() {
        Ok("sleep") => {
            let marker = std::env::var_os("NETGO_ACME_HOOK_MARKER").unwrap();
            std::thread::sleep(Duration::from_secs(2));
            std::fs::write(marker, b"still running").unwrap();
        }
        Ok("failure") => std::process::exit(7),
        _ => {}
    }
}

fn hook_command(mode: &str) -> std::process::Command {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "certificates::tests::hook_fixture",
            "--nocapture",
        ])
        .env("NETGO_ACME_HOOK_FIXTURE", mode);
    command
}

#[tokio::test]
async fn hook_deadline_kills_the_child_and_reports_exit_failures() {
    let (directory, _, _, _) = fixture();
    let marker = directory.path().join("late-hook-output");
    let mut command = hook_command("sleep");
    command.env("NETGO_ACME_HOOK_MARKER", &marker);
    let started = std::time::Instant::now();
    let result = run_hook(command, Duration::from_millis(250)).await;
    assert!(matches!(result, Err(Error::Platform(ref detail)) if detail.contains("deadline")));
    assert!(started.elapsed() < Duration::from_secs(5));
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!marker.exists(), "timed-out hook must not continue running");
    assert!(
        run_hook(hook_command("failure"), Duration::from_secs(5))
            .await
            .is_err()
    );
    run_hook(hook_command("success"), Duration::from_secs(5))
        .await
        .unwrap();
}
