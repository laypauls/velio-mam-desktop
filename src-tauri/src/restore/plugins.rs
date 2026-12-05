//! 복원·복구 후처리의 플러그인 부분 (Q7) — 설정 키 병합 규칙과 설치되지 않은 플러그인 데이터 정리.
//!
//! | 키 | 복원 규칙 |
//! |---|---|
//! | `plugin_installed:<id>` | 현재 값으로 대체 (`MAMData/plugins` 패키지는 복원으로 되감기지 않는다) |
//! | `plugin_origin:<id>` | 현재 값으로 대체 (`plugin_installed` 와 같다 — 패키지를 되감지 않으므로 출처도 되감지 않는다) |
//! | `plugin_pkg_hash:<id>` | 현재 값으로 대체 (디스크의 패키지가 되감기지 않으므로 그 내용 해시도 되감지 않는다) |
//! | `plugin_reprocess:<id>` | 백업 값 유지 (`plugin_tasks` 와 함께 되감긴다 — 진행 위치가 작업 행과 맞아야 한다) |
//! | `plugin_bundled_removed:<id>` | 현재 값으로 대체, 설치 여부와 무관 (사용자가 제거한 기본 제공 플러그인이 복원으로 되살아나지 않는다) |
//! | `plugin_enabled:<id>` | 현재 && 백업 (키 없음 = false) |
//! | `plugin_granted:<id>` | 현재 ∩ 백업 |
//! | `plugin_feed_cursor:<id>` | 백업 값 유지 (`search_outbox`·`plugin_tasks` 와 함께 되감긴다) |
//! | `plugin_settings_applied:<id>` | 백업 값 유지 (`plugin_tasks`·`plugin_feed_cursor` 와 함께 되감긴다 — 코드 변경 없음, `merge_plugins` 는 이 접두를 건드리지 않는다) |
//! | `plugin-data/<id>/` (파일 — 설정·이미지) | DB 백업에 들어 있지 않아 되감지 않는다. 복원 뒤 설치되지 않은 id 의 폴더는 삭제, 설치된 id 는 `plugin_images` 와 맞춘다 (`reconcile_plugin_files`) |
//! | `plugin_scopes`·`plugin_scope_folders` (표) | 백업 DB 값 유지 — 폴더 FK 를 가진 `managed_folders` 와 함께 되감긴다 (현재 DB 에서 이어 받지 않는다) |
//!
//! 현재 설치되지 않은 플러그인의 설정 키·`plugin_kv`·`plugin_tasks`·범위(`plugin_scopes`·`plugin_scope_folders`) 행은 지운다 (사용자 결정 2026-11-22). 데이터 소유자는 복원된 DB 자신의
//! 레지스트리(`plugins`)에서 찾는다 — 정수 키(`plugin_ref`)는 DB 마다 달라 현재 DB 에서 가져오지 않고, 설정(`plugin_id` 키)만 이어 받는다.

use std::collections::BTreeSet;

use mam_db::plugin_settings::{
    BUNDLED_REMOVED, ENABLED, FEED_CURSOR, GRANTED, INSTALLED, ORIGIN, PKG_HASH, PutError,
    delete_plugin, delete_prefixed, granted_to_raw, load_prefixed, parse_enabled, parse_granted,
    put,
};
use rusqlite::Connection;

use super::KeptPlugins;

/// 복원 요청 시점의 현재 플러그인 설정. 설치되지 않은 플러그인의 `enabled`·`granted` 는 의미가 없어 버린다.
pub fn read_plugins(conn: &Connection) -> rusqlite::Result<KeptPlugins> {
    let installed = load_prefixed(conn, INSTALLED)?;
    let enabled = load_prefixed(conn, ENABLED)?
        .into_iter()
        .filter(|(id, raw)| installed.contains_key(id) && parse_enabled(raw))
        .map(|(id, _)| id)
        .collect();
    let granted = load_prefixed(conn, GRANTED)?
        .into_iter()
        .filter(|(id, _)| installed.contains_key(id))
        .map(|(id, raw)| (id, parse_granted(&raw)))
        .collect();
    let origin = load_prefixed(conn, ORIGIN)?
        .into_iter()
        .filter(|(id, _)| installed.contains_key(id))
        .collect();
    let pkg_hash = load_prefixed(conn, PKG_HASH)?
        .into_iter()
        .filter(|(id, _)| installed.contains_key(id))
        .collect();
    let bundled_removed = load_prefixed(conn, BUNDLED_REMOVED)?
        .into_iter()
        .filter(|(_, raw)| raw == "true")
        .map(|(id, _)| id)
        .collect();
    Ok(KeptPlugins {
        installed,
        enabled,
        granted,
        origin,
        pkg_hash,
        bundled_removed,
    })
}

fn put_row(conn: &Connection, prefix: &str, id: &str, raw: &str) -> rusqlite::Result<()> {
    match put(conn, prefix, id, raw) {
        Ok(()) => Ok(()),
        Err(PutError::Db(e)) => Err(e),
        // `load_prefixed` 가 이미 걸러낸 ID 만 오므로 도달하지 않는다 — 그래도 행을 쓰지 않고 넘어간다 (거부 쪽)
        Err(PutError::Id(_)) => Ok(()),
    }
}

/// 복원된 DB 의 플러그인 설정 키에 위 규칙을 적용한다 (호출자의 트랜잭션 안에서, 멱등).
pub fn merge_plugins(conn: &Connection, kept: &KeptPlugins) -> rusqlite::Result<()> {
    let backup_enabled = load_prefixed(conn, ENABLED)?;
    let backup_granted = load_prefixed(conn, GRANTED)?;
    let backup_cursors = load_prefixed(conn, FEED_CURSOR)?;

    delete_prefixed(conn, INSTALLED)?;
    delete_prefixed(conn, ENABLED)?;
    delete_prefixed(conn, GRANTED)?;
    delete_prefixed(conn, ORIGIN)?;
    delete_prefixed(conn, PKG_HASH)?;
    delete_prefixed(conn, BUNDLED_REMOVED)?;
    for id in &kept.bundled_removed {
        put_row(conn, BUNDLED_REMOVED, id, "true")?;
    }
    for (id, raw) in &kept.installed {
        put_row(conn, INSTALLED, id, raw)?;
        if let Some(origin) = kept.origin.get(id) {
            put_row(conn, ORIGIN, id, origin)?;
        }
        if let Some(hash) = kept.pkg_hash.get(id) {
            put_row(conn, PKG_HASH, id, hash)?;
        }
        let enabled = kept.enabled.contains(id)
            && backup_enabled.get(id).is_some_and(|raw| parse_enabled(raw));
        put_row(conn, ENABLED, id, &enabled.to_string())?;
        let allowed: BTreeSet<String> = match (kept.granted.get(id), backup_granted.get(id)) {
            (Some(now), Some(then)) => now.intersection(&parse_granted(then)).cloned().collect(),
            _ => BTreeSet::new(),
        };
        put_row(conn, GRANTED, id, &granted_to_raw(&allowed))?;
    }
    for id in backup_cursors
        .keys()
        .filter(|id| !kept.installed.contains_key(*id))
    {
        let _ = delete_plugin(conn, id); // 잘못된 ID 는 `load_prefixed` 가 이미 거른다
    }
    Ok(())
}

/// 설치되지 않은 플러그인의 KV·작업 행을 5,000행씩 배치로 지운다 (배치마다 커밋). 복원된 DB 가 V26 이전 스키마면 할 일이 없다.
pub fn purge_uninstalled_data(conn: &Connection, kept: &KeptPlugins) -> rusqlite::Result<usize> {
    let installed: BTreeSet<String> = kept.installed.keys().cloned().collect();
    mam_db::plugin_data::purge_uninstalled(conn, &installed)
}

/// 자동 복구(원천 DB 손상) 후: 현재 설정을 알 수 없으므로 모든 플러그인을 비활성으로 돌리고 허용 권한을 지운다 —
/// 사용자가 다시 켜고 다시 허용해야 한다. 이전에 활성이던 플러그인 수를 돌려준다 (알림 플래그는 IPC 변경이라 P6/P7 로 미룬다).
pub fn withdraw_plugins(conn: &Connection) -> rusqlite::Result<usize> {
    let enabled = load_prefixed(conn, ENABLED)?;
    let was_enabled = enabled.values().filter(|raw| parse_enabled(raw)).count();
    for id in enabled.keys() {
        put_row(conn, ENABLED, id, "false")?;
    }
    delete_prefixed(conn, GRANTED)?;
    Ok(was_enabled)
}

/// 복원 후 `plugin-data/` 정리 (Q4) — 설정 파일·이미지는 DB 백업에 들어 있지 않아 되감기지 않는다.
/// 현재 설치되지 않은 id 의 폴더는 지우고(`remove_plugin_dir` — 휴지통 rename 후 confined 삭제), 설치된 id 는 백업 DB 의
/// `plugin_images` 와 맞춘다(`reconcile_plugin_images` — 행 없는 파일·파일 없는 행 정리). `.` 으로 시작하는 항목(`.trash`)과 매니페스트 ID 문법이 아닌 이름은 건드리지 않는다.
/// 루트(`plugin-data`)가 정션·심볼릭이면 아무것도 하지 않는다.
/// 항목별 실패는 `warn` 만 남기고 계속한다. 지운 폴더 수를 돌려준다. 복원 DB 가 V36 이전이면 이미지 정리는 건너뛴다.
pub fn reconcile_plugin_files(
    paths: &mam_core::storage::DataPaths,
    conn: &Connection,
    kept: &KeptPlugins,
) -> std::io::Result<usize> {
    use mam_core::plugin_files::PluginDataLayout;

    let layout = PluginDataLayout::new(paths.plugin_data());
    // 루트 자체가 정션·심볼릭이면 그 대상(원본 폴더일 수 있음)의 하위 폴더를 지울 수 있다 — 아무것도 하지 않는다
    match layout.check_root() {
        Ok(()) => {}
        Err(mam_core::plugin_files::LayoutError::Io(e)) => return Err(e),
        Err(_) => {
            tracing::warn!(
                "plugin data root is a reparse point or not a folder; plugin data cleanup after restore skipped"
            );
            return Ok(0);
        }
    }
    let entries = match std::fs::read_dir(layout.root()) {
        Ok(it) => it,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let images = mam_db::plugin_images::images_table_exists(conn).map_err(std::io::Error::other)?;
    let mut removed = 0;
    for entry in entries.flatten() {
        let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        // 매니페스트 플러그인 ID 문법(점 2개 이상 세그먼트)이 아닌 이름은 이 정리의 대상이 아니다 — `vacation`·`2024` 같은 폴더는 건드리지 않는다
        if id.starts_with('.') || !mam_plugin_runtime::is_plugin_id(&id) {
            continue;
        }
        if kept.installed.contains_key(&id) {
            if images
                && let Err(e) =
                    mam_core::plugin_files::images::reconcile_plugin_images(conn, &layout, &id)
            {
                tracing::warn!(plugin_id = %id, kind = ?std::mem::discriminant(&e), "cannot reconcile plugin images after restore");
            }
        } else if let Err(e) = layout.remove_plugin_dir(&id) {
            tracing::warn!(plugin_id = %id, kind = ?e.kind(), "cannot remove plugin data of a plugin that is not installed");
        } else {
            removed += 1;
        }
    }
    Ok(removed)
}
