//! 구성(structure) provider 작업 경로 (T-pstruct-40 ~ 46) — 실제 SQLite·실제 워커·실제 러너. 피드는 `feed_tick` 으로 결정적으로 돌린다.
//! 픽스처 플러그인 `tests/fixtures/jobs/struct` 는 관리 폴더 기준 첫 폴더를 시리즈로, 형제 수를 `label` 로 돌려준다.
//!
//! 분류: Happy(피드 -> 실행 -> 기록) / Concurrency(멱등·형제 재대기 합치기) / Business rule(범위·사용자 수정·두 구성) / Boundary(폴더 상한)
//! 러너는 첫 `run` 에 시작되고 끝까지 둔다(`stop_runner` 는 큐를 종료해 피드도 멈춘다). 대기 작업을 들여다보는 시험은 러너 없이 SQL 로 "완료" 상태를 만든다.

use crate::common_integ;
use crate::common_rt::copy_dir;

use std::path::Path;

use common_integ::Integ;
use mam_core::jobs::JobOutcome;
use mam_db::Priority;
use mam_db::plugin_scope::{Scope, set_scope};

const ID: &str = "com.example.structfix";

fn setup() -> Integ {
    let it = Integ::new();
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("jobs")
        .join("struct");
    let dir = it.rt.src_root.join("structfix");
    copy_dir(&from, &dir);
    let perms = ["asset.read.metadata", "asset.read.location"]
        .map(String::from)
        .to_vec();
    it.rt
        .rt
        .install(&dir, ID, "1.0.0", perms, "en")
        .expect("install the structure fixture");
    it.rt.exec(
        "INSERT INTO managed_folders (volume_id, rel_root, path_key, display_path, created_at)
         SELECT volume_id, 'Shows', 'shows', 'Shows', 1 FROM volumes LIMIT 1",
    );
    it
}

/// 사용자 편집으로 outbox 이벤트를 만들고 피드 한 번 -> 작업 등록
fn touch(it: &Integ, asset: i64, tag: &str) {
    it.edit(asset, tag);
}

/// 자산들을 편집 -> 피드 -> 실행까지 끝낸다 (작업 1건 = 자산 1개)
fn process(it: &Integ, assets: &[i64]) {
    for (i, a) in assets.iter().enumerate() {
        touch(it, *a, &format!("t{a}-{i}"));
    }
    it.jobs.feed_tick();
    let done = it.run(assets.len());
    assert!(
        done.iter().all(|d| matches!(d, Ok(JobOutcome::Done))),
        "{done:?}"
    );
}

type Member = (i64, Option<String>, Option<String>, Option<String>);

/// `(asset, 노드 key_path, label, seen_dir_key)` — 구성 `provider` 의 소속
fn members(it: &Integ, provider: &str) -> Vec<Member> {
    let provider = provider.to_owned();
    it.rt
        .pool
        .read(move |c| {
            let mut st = c.prepare(
                "SELECT m.asset_id, n.key_path, m.label, m.seen_dir_key FROM plugin_struct_members m
                 JOIN plugin_providers v ON v.provider_ref = m.provider_ref
                 LEFT JOIN plugin_struct_nodes n ON n.node_id = m.node_id
                 WHERE v.name = ?1 ORDER BY m.asset_id",
            )?;
            let rows = st.query_map([provider], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .unwrap()
}

fn jobs_with_priority(it: &Integ, priority: i64) -> i64 {
    it.count(&format!(
        "SELECT COUNT(*) FROM jobs WHERE kind = 'plugin' AND status = 'pending' AND priority = {priority}"
    ))
}

fn tv(
    asset: i64,
    key: &str,
    label: &str,
    dir: &str,
) -> (i64, Option<String>, Option<String>, Option<String>) {
    (
        asset,
        Some(key.into()),
        Some(label.into()),
        Some(dir.into()),
    )
}

/// 러너 없이 "처리 끝난" 상태를 만든다 — 구성 `tv` 의 완료 작업 행(레지스트리 포함). 소속 행은 만들지 않는다
fn seed_done(it: &Integ, assets: &[i64]) {
    it.rt.exec(&format!(
        "INSERT OR IGNORE INTO plugins (plugin_id) VALUES ('{ID}');
         INSERT OR IGNORE INTO plugin_providers (plugin_ref, name) SELECT plugin_ref, 'tv' FROM plugins WHERE plugin_id = '{ID}';"
    ));
    for a in assets {
        it.rt.exec(&format!(
            "INSERT INTO plugin_tasks (plugin_ref, provider_ref, asset_id, target_revision, done_revision, status, updated_at)
             SELECT p.plugin_ref, v.provider_ref, {a}, 1, 1, 'done', 0
             FROM plugins p JOIN plugin_providers v USING (plugin_ref) WHERE p.plugin_id = '{ID}' AND v.name = 'tv'"
        ));
    }
}

#[test]
fn t_pstruct_40_feed_runner_and_real_worker_record_the_structure() {
    // Arrange
    let it = setup();
    let a = it.rt.add_asset("Shows/Alpha/E01.mkv");

    // Act — 편집 2번(revision 3) 뒤 피드 1번: 작업 1건으로 합쳐진다
    touch(&it, a, "x1");
    touch(&it, a, "x2");
    it.jobs.feed_tick();
    let done = it.run(1);

    // Assert — 두 구성(tv·alt)이 한 작업에서 기록되고 task 는 현재 revision 까지 done
    assert!(matches!(done[0], Ok(JobOutcome::Done)), "{done:?}");
    assert_eq!(
        members(&it, "tv"),
        vec![tv(a, "alpha", "1", "shows/alpha/")]
    );
    assert_eq!(
        it.count(&format!(
            "SELECT COUNT(*) FROM plugin_tasks WHERE asset_id = {a} AND status = 'done' AND done_revision = target_revision AND target_revision >= 3"
        )),
        2
    );
    assert_eq!(it.count("SELECT COUNT(*) FROM plugin_struct_gens"), 2);
    // 구성 기록은 revision·outbox 를 쓰지 않는다 (사용자 편집 2건뿐)
    assert_eq!(it.count("SELECT COUNT(*) FROM search_outbox"), 2);
    // 알림 — 구성마다 1회(서로 다른 구성은 스로틀이 따로 센다)
    let mut seen: Vec<String> = it
        .struct_events
        .lock()
        .unwrap()
        .iter()
        .map(|e| format!("{}/{}", e.plugin_id, e.provider_id))
        .collect();
    seen.sort();
    assert_eq!(seen, vec![format!("{ID}/alt"), format!("{ID}/tv")]);
}

#[test]
fn t_pstruct_40b_replaying_the_same_feed_range_creates_no_work_and_does_not_revive_done_tasks() {
    // Arrange — 러너 없이: 피드가 작업을 만들고, 그 작업을 완료 상태로 만든 뒤 같은 구간을 되감아 다시 훑는다
    let it = setup();
    let a = it.rt.add_asset("Shows/Alpha/E01.mkv");
    touch(&it, a, "x1");
    it.jobs.feed_tick();
    assert_eq!(
        it.count("SELECT COUNT(*) FROM jobs WHERE kind = 'plugin'"),
        1
    );
    it.rt.exec(
        "UPDATE plugin_tasks SET status = 'done', done_revision = target_revision;
         INSERT INTO plugin_struct_members (plugin_ref, provider_ref, asset_id, node_id, sort_key, confidence, seen_volume_id, seen_dir_key, updated_at)
         SELECT p.plugin_ref, v.provider_ref, 1, NULL, '', 1.0, (SELECT volume_id FROM volumes LIMIT 1), 'shows/alpha/', 0
         FROM plugins p JOIN plugin_providers v USING (plugin_ref) WHERE v.name = 'tv';
         DELETE FROM jobs WHERE kind = 'plugin';",
    );

    // Act
    it.rt.exec(&format!(
        "UPDATE settings SET value = '0' WHERE key = 'plugin_feed_cursor:{ID}'"
    ));
    it.jobs.feed_tick();

    // Assert — 되살아난 작업도, 새 작업 행도 없다 (멱등)
    assert_eq!(
        it.count("SELECT COUNT(*) FROM jobs WHERE kind = 'plugin'"),
        0
    );
    assert_eq!(
        it.count("SELECT COUNT(*) FROM plugin_tasks WHERE status <> 'done'"),
        0
    );
}

#[test]
fn t_pstruct_41_relinked_asset_is_reclassified_and_its_seen_folder_follows() {
    // Arrange
    let it = setup();
    let a = it.rt.add_asset("Shows/Alpha/E01.mkv");
    process(&it, &[a]);

    // Act — 파일이 다른 폴더로 이동(재연결) + 변경 이벤트
    it.rt.exec(&format!(
        "UPDATE file_locations SET rel_path = 'Shows/Beta/E01.mkv', path_key = 'shows/beta/e01.mkv' WHERE asset_id = {a}"
    ));
    touch(&it, a, "moved");
    it.jobs.feed_tick();
    let done = it.run(1);

    // Assert — 새 폴더로 재분류, 처리 시점 폴더 갱신, 비게 된 옛 노드는 정리
    assert!(matches!(done[0], Ok(JobOutcome::Done)), "{done:?}");
    assert_eq!(members(&it, "tv"), vec![tv(a, "beta", "1", "shows/beta/")]);
    assert_eq!(
        it.count("SELECT COUNT(*) FROM plugin_struct_nodes WHERE key_path = 'alpha'"),
        0
    );
}

#[test]
fn t_pstruct_42_new_files_requeue_each_done_sibling_once_at_priority_80() {
    // Arrange — Alpha 폴더에 처리가 끝난 형제 2개 (러너 없이 완료 상태를 만든다)
    let it = setup();
    let (a1, a2) = (
        it.rt.add_asset("Shows/Alpha/E01.mkv"),
        it.rt.add_asset("Shows/Alpha/E02.mkv"),
    );
    seed_done(&it, &[a1, a2]);

    // Act — 같은 폴더에 새 파일 2개가 한 구간에 들어온다
    let (a3, a4) = (
        it.rt.add_asset("Shows/Alpha/E03.mkv"),
        it.rt.add_asset("Shows/Alpha/E04.mkv"),
    );
    touch(&it, a3, "n3");
    touch(&it, a4, "n4");
    it.jobs.feed_tick();

    // Assert — 새 파일 2개(70) + 형제 2개(80, 폴더당 1회)
    assert_eq!(jobs_with_priority(&it, 70), 2);
    assert_eq!(jobs_with_priority(&it, 80), 2);
    assert_eq!(
        it.count("SELECT COUNT(*) FROM plugin_tasks WHERE provider_ref IN (SELECT provider_ref FROM plugin_providers WHERE name = 'tv') AND status = 'pending' AND asset_id IN (1, 2)"),
        2,
        "done_revision 을 낮춰 pending 으로 만든다"
    );
    // 다시 돌면 모두 처리되고 형제 수가 반영된다
    let done = it.run(4);
    assert!(
        done.iter().all(|d| matches!(d, Ok(JobOutcome::Done))),
        "{done:?}"
    );
    let labels: Vec<_> = members(&it, "tv").into_iter().map(|m| m.2).collect();
    assert_eq!(labels, vec![Some("4".to_owned()); 4]);
}

#[test]
fn t_pstruct_42b_a_folder_at_the_direct_member_limit_is_not_requeued() {
    // Arrange — Big 폴더: 처리가 끝난 파일 2,000개(러너 없이 SQL) + 이미 하나
    let it = setup();
    let x = it.rt.add_asset("Shows/Big/x.mkv");
    seed_done(&it, &[x]);
    it.rt.exec(&format!(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2000)
         INSERT INTO media_assets (media_type, file_size, modified_at, created_at, updated_at)
         SELECT 'image', 1, 1, 1, 1 FROM n;
         INSERT INTO file_locations (asset_id, volume_id, rel_path, path_key, last_seen_at)
         SELECT asset_id, (SELECT volume_id FROM volumes LIMIT 1), 'Shows/Big/f' || asset_id || '.mkv', 'shows/big/f' || asset_id || '.mkv', 1
         FROM media_assets WHERE asset_id > {x};
         INSERT INTO plugin_tasks (plugin_ref, provider_ref, asset_id, target_revision, done_revision, status, updated_at)
         SELECT p.plugin_ref, v.provider_ref, a.asset_id, 1, 1, 'done', 0
         FROM media_assets a, plugins p JOIN plugin_providers v USING (plugin_ref)
         WHERE a.asset_id > {x} AND p.plugin_id = '{ID}' AND v.name = 'tv';"
    ));

    // Act — 새 파일 하나가 들어온다
    let y = it.rt.add_asset("Shows/Big/y.mkv");
    touch(&it, y, "n-y");
    it.jobs.feed_tick();

    // Assert — 상한을 넘은 폴더는 재처리하지 않는다 (새 파일의 작업만 70)
    assert_eq!(
        jobs_with_priority(&it, 80),
        0,
        "huge folder is not requeued"
    );
    assert_eq!(jobs_with_priority(&it, 70), 1);
    assert_eq!(
        it.count(&format!(
            "SELECT COUNT(*) FROM plugin_tasks WHERE status = 'done' AND asset_id >= {x}"
        )),
        2001,
        "the done tasks stay done"
    );
}

#[test]
fn t_pstruct_43_deleted_asset_requeues_the_siblings_of_its_last_folder() {
    // Arrange — a1·a2 처리 완료(러너 없이). a2 는 곧 삭제된다
    let it = setup();
    let (a1, a2) = (
        it.rt.add_asset("Shows/Alpha/E01.mkv"),
        it.rt.add_asset("Shows/Alpha/E02.mkv"),
    );
    seed_done(&it, &[a1, a2]);

    // Act — a2 삭제(정리가 소속을 지운 상태 + 위치 분리 + delete 이벤트)
    it.rt.exec(&format!(
        "UPDATE media_assets SET status = 'deleted' WHERE asset_id = {a2};
         UPDATE file_locations SET detached_at = 5 WHERE asset_id = {a2};
         INSERT INTO search_outbox (asset_id, revision, event_type, created_at) VALUES ({a2}, 9, 'delete', 1);"
    ));
    it.jobs.feed_tick();

    // Assert — 마지막 폴더의 남은 형제만 다시 대기 (80), 다시 돌면 형제 수가 1
    assert_eq!(jobs_with_priority(&it, 80), 1);
    let done = it.run(1);
    assert!(matches!(done[0], Ok(JobOutcome::Done)), "{done:?}");
    assert_eq!(
        members(&it, "tv"),
        vec![tv(a1, "alpha", "1", "shows/alpha/")]
    );
}

#[test]
fn t_pstruct_44_user_overrides_survive_a_provider_rerun() {
    // Arrange — a1 은 alpha, a2 는 beta 로 분류됐고 사용자가 a1 을 beta 로 옮겼다 (수정)
    let it = setup();
    let (a1, a2) = (
        it.rt.add_asset("Shows/Alpha/E01.mkv"),
        it.rt.add_asset("Shows/Beta/E01.mkv"),
    );
    process(&it, &[a1, a2]);
    it.rt.exec(&format!(
        "INSERT INTO plugin_struct_overrides (plugin_ref, provider_ref, asset_id, node_id, updated_at)
         SELECT n.plugin_ref, n.provider_ref, {a1}, n.node_id, 1 FROM plugin_struct_nodes n
         JOIN plugin_providers v ON v.provider_ref = n.provider_ref
         WHERE v.name = 'tv' AND n.key_path = 'beta'"
    ));
    let before = it.count("SELECT node_id FROM plugin_struct_overrides");

    // Act — a1 이 다시 처리된다 (새 revision)
    touch(&it, a1, "again");
    it.jobs.feed_tick();
    let done = it.run(1);

    // Assert — 소속(원래 분류)은 새 결과로 기록되지만 수정은 그대로다
    assert!(matches!(done[0], Ok(JobOutcome::Done)), "{done:?}");
    assert_eq!(it.count("SELECT COUNT(*) FROM plugin_struct_overrides"), 1);
    assert_eq!(
        it.count("SELECT node_id FROM plugin_struct_overrides"),
        before
    );
    assert_eq!(
        members(&it, "tv")[0],
        tv(a1, "alpha", "1", "shows/alpha/"),
        "the provider's own placement stays alpha; the override applies at read time"
    );
}

#[test]
fn t_pstruct_45_two_structures_hold_the_same_asset_independently() {
    // Arrange / Act
    let it = setup();
    let a = it.rt.add_asset("Shows/Alpha/E01.mkv");
    process(&it, &[a]);

    // Assert — tv 는 시리즈 노드, alt 는 단일 노드 'all' — 같은 자산이 두 구성에 각각 소속
    assert_eq!(members(&it, "tv")[0].1.as_deref(), Some("alpha"));
    let alt = members(&it, "alt");
    assert_eq!(alt.len(), 1);
    assert_eq!(alt[0].1.as_deref(), Some("all"));
    assert_eq!(
        it.count("SELECT COUNT(DISTINCT provider_ref) FROM plugin_struct_nodes"),
        2
    );
}

#[test]
fn t_pstruct_46_out_of_scope_assets_are_closed_without_a_call_or_a_member_row() {
    // Arrange — 대기 작업이 올라간 뒤(러너 시작 전) 플러그인 범위가 다른 관리 폴더 하나로 좁혀진다
    let it = setup();
    let a = it.rt.add_asset("Shows/Alpha/E01.mkv");
    touch(&it, a, "x");
    it.jobs.feed_tick();
    it.rt
        .pool
        .write(Priority::High, |c| {
            c.execute(
                "INSERT INTO managed_folders (volume_id, rel_root, path_key, display_path, created_at)
                 SELECT volume_id, 'keep', 'keep', 'keep', 1 FROM volumes LIMIT 1",
                [],
            )?;
            let folder = c.last_insert_rowid();
            let tx = c.transaction()?;
            set_scope(&tx, ID, &Scope::Folders(vec![folder]), 1)
                .map_err(|e| mam_db::DbError::Io(std::io::Error::other(e.to_string())))?;
            tx.commit()?;
            Ok(())
        })
        .unwrap();

    // Act
    let done = it.run(1);

    // Assert — 호출 없이 done(out_of_scope), 소속 행 없음, 알림 없음
    assert!(matches!(done[0], Ok(JobOutcome::Done)), "{done:?}");
    assert_eq!(
        it.count(&format!(
            "SELECT COUNT(*) FROM plugin_tasks WHERE asset_id = {a} AND status = 'done' AND last_error = 'out_of_scope'"
        )),
        2
    );
    assert!(members(&it, "tv").is_empty() && members(&it, "alt").is_empty());
    assert!(it.struct_events.lock().unwrap().is_empty());
}

#[test]
fn t_pstruct_48_housekeeping_prunes_empty_nodes_left_by_deleted_assets_but_keeps_referenced_ones() {
    // Arrange — 두 시리즈, 둘 다 자산 삭제로 소속이 지워졌다 + beta 는 사용자 수정이 가리킨다
    let it = setup();
    let (a1, a2) = (
        it.rt.add_asset("Shows/Alpha/E01.mkv"),
        it.rt.add_asset("Shows/Beta/E01.mkv"),
    );
    process(&it, &[a1, a2]);
    it.rt.exec(&format!(
        "INSERT INTO plugin_struct_overrides (plugin_ref, provider_ref, asset_id, node_id, updated_at)
         SELECT n.plugin_ref, n.provider_ref, {a1}, n.node_id, 1 FROM plugin_struct_nodes n
         JOIN plugin_providers v ON v.provider_ref = n.provider_ref WHERE v.name = 'tv' AND n.key_path = 'beta';
         DELETE FROM plugin_struct_members WHERE asset_id IN ({a1}, {a2});"
    ));
    assert_eq!(
        it.count("SELECT COUNT(*) FROM plugin_struct_nodes WHERE key_path IN ('alpha', 'beta')"),
        2
    );

    // Act — 하우스키핑 간격 0 으로 피드 한 번
    it.jobs.set_tuning(mam_plugin_runtime::jobs::JobsTuning {
        prune_interval: std::time::Duration::ZERO,
        ..Default::default()
    });
    it.jobs.feed_tick();

    // Assert — 참조 없는 alpha 는 지워지고, 수정이 가리키는 beta 는 남는다
    assert_eq!(
        it.count("SELECT COUNT(*) FROM plugin_struct_nodes WHERE key_path = 'alpha'"),
        0
    );
    assert_eq!(
        it.count("SELECT COUNT(*) FROM plugin_struct_nodes WHERE key_path = 'beta'"),
        1
    );
}
