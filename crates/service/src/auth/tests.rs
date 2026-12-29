use super::*;
use netgo_store::Sqlite;
use std::path::PathBuf;

fn path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.cache/tests/backend-maintenance/login")
        .join(format!("{}.sqlite", crypto::id()))
}

#[test]
fn login_budget_survives_reopen_and_expires_at_the_window_boundary() {
    let path = path();
    let at = DateTime::from_timestamp_millis(1_700_000_000_000).unwrap();
    let store = Sqlite::open(&path).unwrap();
    transaction(&store, true, |unit| {
        for _ in 0..5 {
            assert!(login_attempt(unit, "reader", at)?);
        }
        assert!(!login_attempt(unit, "reader", at)?);
        assert!(unit.secret("login-limit:reader")?.is_none());
        Ok(())
    })
    .unwrap();
    drop(store);
    let store = Sqlite::open(&path).unwrap();
    transaction(&store, true, |unit| {
        assert!(!login_attempt(
            unit,
            "reader",
            at + Duration::milliseconds(59_999)
        )?);
        assert!(login_attempt(unit, "reader", at + Duration::seconds(60))?);
        let saved = unit.get(Kind::Operation, "login-limit:reader")?.unwrap();
        assert_eq!(saved["attempts"], json!([at.timestamp_millis() + 60_000]));
        assert_eq!(saved["expires_at"], json!(at + Duration::seconds(120)));
        Ok(())
    })
    .unwrap();
}

#[test]
fn alias_capacity_is_bounded_and_expired_buckets_are_reclaimed() {
    let store = Sqlite::open(&path()).unwrap();
    let at = DateTime::from_timestamp_millis(1_700_000_000_000).unwrap();
    transaction(&store, true, |unit| {
        for index in 0..MAX_LOGIN_LIMITS {
            unit.put(
                Kind::Operation,
                &format!("login-limit:alias-{index}"),
                &json!({
                    "user_id": LOGIN_LIMIT_OWNER,
                    "attempts": [at.timestamp_millis()],
                    "expires_at": at + Duration::seconds(60),
                }),
            )?;
        }
        unit.put(
            Kind::Operation,
            "unrelated",
            &json!({
                "user_id": "authentication", "expires_at": at,
            }),
        )?;
        assert!(!login_attempt(unit, "new-alias", at)?);
        assert!(
            unit.get(Kind::Operation, "login-limit:new-alias")?
                .is_none()
        );
        assert!(login_attempt(unit, "alias-0", at)?);
        assert!(login_attempt(
            unit,
            "new-alias",
            at + Duration::seconds(60)
        )?);
        assert_eq!(
            select::<u64>(
                unit,
                Selection::OperationCount {
                    owner: LOGIN_LIMIT_OWNER,
                    now_ms: (at + Duration::seconds(60)).timestamp_millis(),
                }
            )?,
            [1],
        );
        assert!(unit.get(Kind::Operation, "login-limit:alias-0")?.is_none());
        assert!(unit.get(Kind::Operation, "unrelated")?.is_some());
        Ok(())
    })
    .unwrap();
}
