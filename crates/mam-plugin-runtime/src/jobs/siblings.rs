//! 형제 재처리 (V15, 명세 §5) — 폴더에 파일이 추가·제거·이동되면 그 폴더의 **이미 끝난** 구성 작업을 다시 대기시킨다.
//!
//! 피드 쓰기 트랜잭션 안에서(`enqueue_jobs_tx` 뒤, `set_feed_cursor` 앞) 구간 `(after, upto]` 의 변경 자산을 폴더로 모으고
//! (`BTreeSet` — 한 구간 안에서 폴더당 1회), 폴더마다 `dir_members` 직계 파일의 완료 작업을 `requeue_done` 한다.
//! 직계가 상한을 넘는 폴더(`truncated`)는 재처리하지 않고 로그만 남긴다. 작업 행이 없는 자산은 만들지 않는다(Q3 원칙).

use std::collections::BTreeSet;

use mam_core::plugin_struct::siblings::dir_members;
use mam_db::plugin_registry;
use mam_db::plugin_struct::SIBLING_PRIORITY;
use mam_db::plugin_struct::requeue::{SiblingChange, last_dir, requeue_done, sibling_changes};
use mam_db::plugin_tasks::enqueue_jobs_tx;
use rusqlite::Transaction;

/// 변경으로 형제를 다시 봐야 하는 폴더들 `(volume_id, dir)` — 판정은 명세 §5.2
///
/// - **추가**: 현재 폴더(활성 자산·활성 위치·present)가 있고, 소속이 없거나 처리 때의 폴더(`seen`)와 다르면 현재 폴더
/// - **제거**: `seen` 이 있고 현재 폴더와 다르면(현재 폴더 없음 포함) `seen` 폴더
/// - **삭제된 자산**: 소속이 없고 활성이 아니면 마지막 위치의 폴더(`last`)
pub(super) fn changed_folders(
    changes: &[SiblingChange],
    mut last: impl FnMut(i64) -> rusqlite::Result<Option<(i64, String)>>,
) -> rusqlite::Result<BTreeSet<(i64, String)>> {
    let mut folders = BTreeSet::new();
    for ch in changes {
        let current = match (&ch.volume_id, &ch.cur_dir) {
            (Some(v), Some(d))
                if ch.status == "active" && ch.presence.as_deref() == Some("present") =>
            {
                Some((*v, d.clone()))
            }
            _ => None,
        };
        let seen = match (ch.seen_volume_id, &ch.seen_dir_key) {
            (Some(v), Some(d)) => Some((v, d.clone())),
            _ => None,
        };
        if let Some(cur) = &current
            && (!ch.has_member || seen.as_ref() != Some(cur))
        {
            folders.insert(cur.clone());
        }
        if let Some(s) = &seen
            && current.as_ref() != Some(s)
        {
            folders.insert(s.clone());
        }
        if !ch.has_member
            && ch.status != "active"
            && let Some(dir) = last(ch.asset_id)?
        {
            folders.insert(dir);
        }
    }
    Ok(folders)
}

/// 피드 구간 하나의 형제 재처리. 다시 대기시킨 작업 수를 돌려준다 (호출자의 트랜잭션 안에서 — 커밋·롤백은 호출자 몫)
pub(super) fn requeue_for_batch(
    tx: &Transaction<'_>,
    plugin: &str,
    provider: &str,
    kinds_json: &str,
    after: i64,
    upto: i64,
    now: i64,
) -> rusqlite::Result<usize> {
    // 읽기 경로 — 레지스트리 행이 없으면(아직 아무것도 기록한 적 없음) 재대기할 작업도 없다
    let Some(plugin_ref) = plugin_registry::lookup(tx, plugin)? else {
        return Ok(0);
    };
    let Some(provider_ref) = plugin_registry::lookup_provider(tx, plugin_ref, provider)? else {
        return Ok(0);
    };
    let changes = sibling_changes(tx, plugin_ref, provider_ref, after, upto, kinds_json)?;
    if changes.is_empty() {
        return Ok(0);
    }
    let folders = changed_folders(&changes, |asset| last_dir(tx, asset))?;
    let mut requeued = 0;
    for (volume, dir) in folders {
        let members = dir_members(tx, volume, &dir)?;
        if members.truncated {
            tracing::info!(
                plugin,
                provider,
                "sibling requeue skipped: folder too large"
            );
            continue;
        }
        let ids: Vec<i64> = members.entries.iter().map(|e| e.asset_id).collect();
        let pending = requeue_done(tx, plugin_ref, provider_ref, &ids, now)?;
        enqueue_jobs_tx(tx, &pending, SIBLING_PRIORITY, now)?;
        requeued += pending.len();
    }
    Ok(requeued)
}

#[cfg(test)]
mod tests {
    //! 분류: Business rule(추가·제거·삭제 판정) / Boundary(같은 폴더·present 아님) — 순수 판정 함수. DB 경로는 `tests/struct_jobs.rs`.
    use super::*;

    fn change(asset: i64) -> SiblingChange {
        SiblingChange {
            asset_id: asset,
            status: "active".into(),
            media_type: "video".into(),
            seen_volume_id: None,
            seen_dir_key: None,
            has_member: false,
            volume_id: Some(1),
            cur_dir: Some("a/".into()),
            presence: Some("present".into()),
        }
    }

    fn folders(changes: &[SiblingChange], last: Option<(i64, String)>) -> Vec<(i64, String)> {
        changed_folders(changes, |_| Ok(last.clone()))
            .unwrap()
            .into_iter()
            .collect()
    }

    #[test]
    fn t_pstruct_42a_new_asset_adds_its_folder_and_same_folder_changes_do_nothing() {
        let new = change(1);
        let mut same = change(2);
        same.has_member = true;
        same.seen_volume_id = Some(1);
        same.seen_dir_key = Some("a/".into());
        assert_eq!(folders(&[new, same], None), vec![(1, "a/".to_owned())]);
        let mut only_same = change(3);
        only_same.has_member = true;
        only_same.seen_volume_id = Some(1);
        only_same.seen_dir_key = Some("a/".into());
        assert!(
            folders(&[only_same], None).is_empty(),
            "태그 편집 같은 변경은 폴더를 건드리지 않는다"
        );
    }

    #[test]
    fn t_pstruct_42b_move_touches_both_folders_and_missing_file_touches_the_seen_folder() {
        let mut moved = change(1);
        moved.has_member = true;
        moved.seen_volume_id = Some(1);
        moved.seen_dir_key = Some("old/".into());
        let mut gone = change(2);
        gone.has_member = true;
        gone.seen_volume_id = Some(1);
        gone.seen_dir_key = Some("a/".into());
        gone.presence = Some("missing".into());
        assert_eq!(
            folders(&[moved, gone], None),
            vec![(1, "a/".to_owned()), (1, "old/".to_owned())]
        );
    }

    #[test]
    fn t_pstruct_43a_deleted_asset_without_member_uses_its_last_folder() {
        let mut deleted = change(1);
        deleted.status = "deleted".into();
        deleted.volume_id = None;
        deleted.cur_dir = None;
        deleted.presence = None;
        assert_eq!(
            folders(&[deleted.clone()], Some((7, "z/".into()))),
            vec![(7, "z/".to_owned())]
        );
        assert!(
            folders(&[deleted], None).is_empty(),
            "위치 기록이 없으면 건너뛴다"
        );
    }
}
