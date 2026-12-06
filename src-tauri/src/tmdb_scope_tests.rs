// 분류: Business rule (성공 1회·실패 0회) / Validation (잘못된 인자·없는 대상) / Boundary (같은 경로 이전)
// T-ipc-tmdb-05 — 그룹 command(생성·수정·삭제)와 폴더 숨김·경로 이전 command 본문이 성공했을 때만 `scope_changed` 알림을 정확히 1회 보낸다.
// 실제 SQLite·실제 `LibraryGroups`·실제 `Ingest` (알림은 계수기 — 코어의 즉시 재판정은 `tmdb_scope` 시험이 확인한다).
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use mam_core::ingest::{Ingest, IngestConfig, IngestDeps};
use mam_core::scan::IngestError;
use mam_core::{Blake3Hasher, WindowsFileIdentity, WindowsVolumes};
use mam_db::{DbPool, SystemClock, migrate, open};

use super::*;
use crate::struct_test_env::SEnv;

fn counter() -> (ScopeNotifier, Arc<AtomicUsize>) {
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = Arc::clone(&n);
    (
        ScopeNotifier::from_fn(Arc::new(move || {
            n2.fetch_add(1, Ordering::SeqCst);
        })),
        n,
    )
}

fn hits(n: &AtomicUsize) -> usize {
    n.load(Ordering::SeqCst)
}

#[test]
fn t_ipc_tmdb_05_group_commands_notify_once_on_success_and_never_on_failure() {
    // Arrange
    let env = SEnv::new();
    let (scope, n) = counter();
    let folder = env.folder("shows", false);

    // Act / Assert: 생성 성공 → 1회
    let g = create_group_notifying(&env.groups, &scope, "TV", &[folder]).unwrap();
    assert_eq!(hits(&n), 1);
    // 생성 실패(빈 이름·중복 이름·없는 폴더) → 늘지 않는다
    assert!(create_group_notifying(&env.groups, &scope, "  ", &[]).is_err());
    assert!(create_group_notifying(&env.groups, &scope, "TV", &[]).is_err());
    assert!(create_group_notifying(&env.groups, &scope, "Other", &[987_654]).is_err());
    assert_eq!(hits(&n), 1);

    // 수정 성공(이름·폴더 교체) → +1, 인자 없는 수정(현재 값 반환)도 성공이므로 +1
    update_group_notifying(&env.groups, &scope, g.group_id, Some("TV shows"), None).unwrap();
    update_group_notifying(&env.groups, &scope, g.group_id, None, Some(&[])).unwrap();
    assert_eq!(hits(&n), 3);
    // 수정 실패(그룹 번호 0·없는 그룹·없는 폴더·빈 이름) → 늘지 않는다
    for r in [
        update_group_notifying(&env.groups, &scope, 0, Some("x"), None),
        update_group_notifying(&env.groups, &scope, 999_999, Some("x"), None),
        update_group_notifying(&env.groups, &scope, g.group_id, None, Some(&[424_242])),
        update_group_notifying(&env.groups, &scope, g.group_id, Some(" "), None),
    ] {
        assert!(r.is_err());
    }
    assert_eq!(hits(&n), 3);

    // 삭제 성공 → +1, 없는 그룹·잘못된 번호 → 늘지 않는다
    delete_group_notifying(&env.groups, &env.svc, &scope, g.group_id).unwrap();
    assert_eq!(hits(&n), 4);
    assert!(delete_group_notifying(&env.groups, &env.svc, &scope, g.group_id).is_err());
    assert!(delete_group_notifying(&env.groups, &env.svc, &scope, 0).is_err());
    assert_eq!(hits(&n), 4);
}

struct Fx {
    _dir: tempfile::TempDir,
    media: PathBuf,
    other: PathBuf,
    ingest: Arc<Ingest>,
}

fn fixture() -> Fx {
    let dir = tempfile::TempDir::new().unwrap();
    let base = std::fs::canonicalize(dir.path()).unwrap();
    let data = base.join("MAMData");
    let (media, other) = (base.join("media"), base.join("other"));
    std::fs::create_dir_all(media.join("sub")).unwrap();
    std::fs::create_dir_all(other.join("sub")).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(media.join("a.jpg"), b"a").unwrap();
    let db = data.join("mam.sqlite");
    let mut conn = open(&db).unwrap();
    migrate(&mut conn, &data.join("backups"), &SystemClock).unwrap();
    drop(conn);
    let ingest = Ingest::new(
        IngestDeps {
            pool: Arc::new(DbPool::open(&db, 2).unwrap()),
            clock: Arc::new(SystemClock),
            volumes: Arc::new(WindowsVolumes),
            identity: Arc::new(WindowsFileIdentity),
            hasher: Arc::new(Blake3Hasher),
        },
        IngestConfig {
            auto_excludes: vec![data],
            ..IngestConfig::default()
        },
    );
    Fx {
        _dir: dir,
        media,
        other,
        ingest,
    }
}

#[test]
fn t_ipc_tmdb_05b_folder_hide_and_relocate_notify_once_on_success_and_never_on_failure() {
    // Arrange
    let fx = fixture();
    let (scope, n) = counter();
    let id = fx
        .ingest
        .add_folder(fx.media.to_str().unwrap())
        .unwrap()
        .folder_id;

    // Act / Assert: 숨김·해제(같은 값 재설정 포함) 성공 → 매번 1회, 없는 폴더 → 0회
    set_folder_hidden_notifying(&fx.ingest, &scope, id, true).unwrap();
    set_folder_hidden_notifying(&fx.ingest, &scope, id, true).unwrap();
    set_folder_hidden_notifying(&fx.ingest, &scope, id, false).unwrap();
    assert_eq!(hits(&n), 3);
    assert!(matches!(
        set_folder_hidden_notifying(&fx.ingest, &scope, 9_999, true),
        Err(IngestError::NotFound)
    ));
    assert_eq!(hits(&n), 3);

    // 경로 이전: 같은 경로(SamePath)·없는 폴더·없는 경로 → 0회, 성공 → 1회
    assert!(relocate_folder_notifying(&fx.ingest, &scope, id, fx.media.to_str().unwrap()).is_err());
    assert!(
        relocate_folder_notifying(&fx.ingest, &scope, 9_999, fx.other.to_str().unwrap()).is_err()
    );
    assert!(
        relocate_folder_notifying(
            &fx.ingest,
            &scope,
            id,
            fx.other.join("missing").to_str().unwrap()
        )
        .is_err()
    );
    assert_eq!(hits(&n), 3);
    relocate_folder_notifying(&fx.ingest, &scope, id, fx.other.to_str().unwrap()).unwrap();
    assert_eq!(hits(&n), 4);
}

#[test]
fn t_ipc_tmdb_05c_on_success_passes_the_result_through_unchanged_and_the_product_wiring_wakes_the_service()
 {
    // Arrange
    let (scope, n) = counter();

    // Act
    let ok: Result<i32, &str> = scope.on_success(Ok(7));
    let err: Result<i32, &str> = scope.on_success(Err("boom"));

    // Assert
    assert_eq!((ok, err), (Ok(7), Err("boom")));
    assert_eq!(hits(&n), 1);
    // 제품 구성 — 서비스의 `scope_changed` 를 부른다: scope 로 미뤄 둔 요청이 즉시 대상이 된다
    let t = crate::tmdb_test_env::TEnv::new();
    let (pr, now) = (t.s.pr, crate::tmdb_test_env::T0);
    t.s.exec(&format!(
        "INSERT INTO tmdb_requests (plugin_ref, request_key, kind, params, state, reason, priority, next_at, created_at, updated_at)
         VALUES ({pr}, 's1:multi:ko-KR:q', 'search', '{{}}', 'deferred', 'scope', 30, {}, {now}, {now})",
        now + 600_000
    ));
    t.stack.scope.changed();
    assert_eq!(
        t.s.count(&format!(
            "SELECT COUNT(*) FROM tmdb_requests WHERE next_at <= {now} AND reason = 'scope'"
        )),
        1
    );
}
