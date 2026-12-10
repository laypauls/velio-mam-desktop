//! 구성 보기 게이트웨이 (T-pstruct-30 ~ 35) — `asset.get` 의 `relPath`·`sizeBytes`, `asset.siblings`, `record_structure_output`.
//! 실제 SQLite(마이그레이션 V35 포함), 게이트 ON(권한 있음/없음 둘 다) 상태로 검증한다.
//!
//! 분류: Happy / Business rule(권한·범위) / Validation(출력 검증) / Boundary(상한) / External(롤백)

use crate::common;

use common::*;
use mam_db::Priority;
use mam_db::plugin_settings::{INSTALLED, put};
use mam_plugin_gateway::{Completion, RecordError, StructOpts};
use mam_plugin_manifest::Permission as P;
use serde_json::{Value, json};

const PLUGIN: &str = "com.example.struct";
const OPTS: StructOpts = StructOpts {
    max_depth: 2,
    shape: None,
};

fn install(fx: &Fx) {
    fx.pool
        .write(Priority::High, |c| {
            put(
                c,
                INSTALLED,
                PLUGIN,
                r#"{"version":"1.0.0","installedAt":1}"#,
            )
            .unwrap();
            Ok(())
        })
        .unwrap();
}

fn add_task(fx: &Fx, asset: i64) -> i64 {
    fx.exec(&format!(
        "INSERT OR IGNORE INTO plugins (plugin_id) VALUES ('{PLUGIN}')"
    ));
    fx.exec(&format!("INSERT OR IGNORE INTO plugin_providers (plugin_ref, name) SELECT plugin_ref, 'tv' FROM plugins WHERE plugin_id = '{PLUGIN}'"));
    fx.exec(&format!("INSERT INTO plugin_tasks (plugin_ref, provider_ref, asset_id, target_revision, updated_at) SELECT p.plugin_ref, v.provider_ref, {asset}, 1, 0 FROM plugins p JOIN plugin_providers v USING (plugin_ref) WHERE p.plugin_id = '{PLUGIN}' AND v.name = 'tv'"));
    fx.count(&format!(
        "SELECT task_id FROM plugin_tasks WHERE asset_id = {asset}"
    ))
}

struct Setup {
    fx: Fx,
    plugin: mam_plugin_manifest::PluginId,
    asset: i64,
    task: i64,
}

impl Setup {
    fn new() -> Self {
        let fx = Fx::new();
        let plugin = fx.full_plugin(PLUGIN);
        install(&fx);
        fx.add_folder("Shows");
        let asset = fx.add_asset("video", "Shows/Breaking Bad/E01.mkv");
        let task = add_task(&fx, asset);
        Self {
            fx,
            plugin,
            asset,
            task,
        }
    }

    fn record(&self, out: Value) -> Result<mam_plugin_gateway::Recorded, RecordError> {
        self.fx.gw.record_structure_output(
            PLUGIN,
            "tv",
            self.asset,
            out,
            Completion {
                task_id: self.task,
                processed_rev: 1,
            },
            OPTS,
            soon(),
        )
    }

    fn rows(&self) -> (i64, i64, i64) {
        (
            self.fx.count("SELECT COUNT(*) FROM plugin_struct_nodes"),
            self.fx.count("SELECT COUNT(*) FROM plugin_struct_members"),
            self.fx.count("SELECT COUNT(*) FROM plugin_struct_gens"),
        )
    }

    fn task_row(&self) -> (String, i64) {
        let t = self.task;
        self.fx.read(|c| {
            c.query_row(
                "SELECT status, done_revision FROM plugin_tasks WHERE task_id = ?1",
                [t],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
        })
    }

    fn assert_untouched(&self) {
        assert_eq!(self.rows(), (0, 0, 0));
        assert_eq!(self.task_row(), ("pending".into(), 0));
    }
}

fn good() -> Value {
    json!({"path": [{"key": "bb", "title": "브레이킹 배드"}, {"key": "s01", "title": "시즌 1", "sort": 1}],
           "sort": 1, "label": "E01", "confidence": 0.9})
}

#[test]
fn t_pstruct_30_asset_get_adds_size_always_and_rel_path_only_with_the_location_permission() {
    // Arrange
    let fx = Fx::new();
    fx.add_folder("Shows");
    let inside = fx.add_asset("video", "Shows/Breaking Bad/Season 01/E03.mkv");
    let outside = fx.add_asset("video", "Elsewhere/x.mkv");
    fx.exec(&format!(
        "UPDATE media_assets SET file_size = 734003200 WHERE asset_id = {inside}"
    ));
    let with = fx.full_plugin("com.example.loc");
    let without = fx.plugin(
        "com.example.noloc",
        &ALL_PERMS,
        Some(&granted_json(&[P::AssetReadMetadata])),
        Some("true"),
    );
    let ids = [inside, outside];

    // Act
    let a = fx
        .call(&with, &ids, "asset.get", json!({"assetId": inside}))
        .unwrap();
    let b = fx
        .call(&with, &ids, "asset.get", json!({"assetId": outside}))
        .unwrap();
    let c = fx
        .call(&without, &ids, "asset.get", json!({"assetId": inside}))
        .unwrap();

    // Assert — 권한 있음: 폴더 기준 상대 경로(드라이브·볼륨 없음), 폴더 밖은 null. 권한 없음: 키 자체가 없다
    assert_eq!(a["relPath"], json!("Breaking Bad/Season 01/E03.mkv"));
    assert_eq!(a["sizeBytes"], json!(734003200));
    assert_eq!(b["relPath"], Value::Null);
    assert!(c.get("relPath").is_none(), "{c}");
    assert_eq!(c["sizeBytes"], json!(734003200));
    for leak in [
        "Z:",
        "SecretVolumeLabel",
        "SecretMount",
        "SecretLibrary",
        "vol-x",
    ] {
        assert!(
            !a.to_string().contains(leak) && !b.to_string().contains(leak),
            "{leak}"
        );
    }
}

#[test]
fn t_pstruct_31_siblings_gate_scope_data_only_ids_and_truncation() {
    // Arrange — Shows/A 에 3개(+하위 폴더 1개), 다른 폴더 1개
    let fx = Fx::new();
    let p = fx.full_plugin("com.example.sib");
    let denied = fx.plugin(
        "com.example.nosib",
        &ALL_PERMS,
        Some(&granted_json(&[P::AssetReadMetadata])),
        Some("true"),
    );
    fx.add_folder("Shows");
    let e1 = fx.add_asset("video", "Shows/A/E01.mkv");
    let e2 = fx.add_asset("video", "Shows/A/E02.mkv");
    let e3 = fx.add_asset("video", "Shows/A/E03.mkv");
    let _sub = fx.add_asset("video", "Shows/A/sub/z.mkv");
    let other = fx.add_asset("video", "Shows/B/x.mkv");
    fx.exec(&format!(
        "UPDATE media_assets SET file_size = 700 WHERE asset_id = {e2}"
    ));
    fx.exec(&format!(
        "UPDATE file_locations SET presence = 'missing' WHERE asset_id = {e3}"
    ));
    let calls =
        |who, ids: &[i64], id: i64| fx.call(who, ids, "asset.siblings", json!({"assetId": id}));

    // Act / Assert — 정상: 직계만, 자기 자신 포함, path_key 순, missing 제외
    let ok = calls(&p, &[e1], e1).unwrap();
    assert_eq!(ok["truncated"], json!(false));
    assert_eq!(
        ok["items"],
        json!([
            {"assetId": e1, "fileName": "E01.mkv", "sizeBytes": 1, "mediaType": "video"},
            {"assetId": e2, "fileName": "E02.mkv", "sizeBytes": 700, "mediaType": "video"},
        ])
    );
    // 권한 없음 / 범위 밖(다른 자산 id)
    assert_eq!(Fx::err_code(calls(&denied, &[e1], e1)), "permission_denied");
    assert_eq!(Fx::err_code(calls(&p, &[e1], other)), "not_found");
    // 형제 id 는 데이터일 뿐 — asset.get 으로 열 수 없다
    let sibling_id = ok["items"][1]["assetId"].as_i64().unwrap();
    assert_eq!(
        Fx::err_code(fx.call(&p, &[e1], "asset.get", json!({"assetId": sibling_id}))),
        "not_found"
    );
    // 잘못된 params
    assert_eq!(
        Fx::err_code(fx.call(&p, &[e1], "asset.siblings", json!({"assetId": e1, "x": 1}))),
        "bad_request"
    );

    // 상한: 직계 2,000개에 닿으면 truncated
    let vol = fx.volume_id();
    fx.exec(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2000)
             INSERT INTO media_assets (media_type, file_size, modified_at, created_at, updated_at)
             SELECT 'video', 1, 1, 1, 1 FROM n",
    );
    fx.exec(&format!(
        "INSERT INTO file_locations (asset_id, volume_id, rel_path, path_key, last_seen_at)
         SELECT asset_id, {vol}, 'Big/f' || asset_id || '.mkv', 'big/f' || asset_id || '.mkv', 1
         FROM media_assets WHERE asset_id > {other}"
    ));
    let first_big = fx.count(&format!(
        "SELECT MIN(asset_id) FROM media_assets WHERE asset_id > {other}"
    ));
    let big = calls(&p, &[first_big], first_big).unwrap();
    assert_eq!(big["truncated"], json!(true));
    assert_eq!(big["items"].as_array().unwrap().len(), 2000);
}

#[test]
fn t_pstruct_32_records_nodes_member_generation_and_completion_in_one_transaction() {
    // Arrange
    let s = Setup::new();

    // Act
    let r = s.record(good()).unwrap();

    // Assert — 노드 2개(부모-자식), 소속은 잎 노드, 세대 1, 작업 완료, 처리 시점 폴더 기록
    assert_eq!(r.done_rev, 1);
    assert_eq!(s.rows(), (2, 1, 1));
    assert_eq!(s.task_row(), ("done".into(), 1));
    let (leaf_depth, title, sort, label, conf, vol_ok, dir): (i64, String, String, String, f64, bool, String) = s.fx.read(|c| {
        c.query_row(
            "SELECT n.depth, n.title, m.sort_key, m.label, m.confidence, m.seen_volume_id IS NOT NULL, m.seen_dir_key
             FROM plugin_struct_members m JOIN plugin_struct_nodes n ON n.node_id = m.node_id",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
        )
        .unwrap()
    });
    assert_eq!(
        (leaf_depth, title.as_str(), sort.as_str()),
        (2, "시즌 1", "0000000001")
    );
    assert_eq!(
        (label.as_str(), conf, vol_ok, dir.as_str()),
        ("E01", 0.9, true, "shows/breaking bad/")
    );
    // 원본 미변경·revision 불변: 구성 기록은 outbox 를 쓰지 않는다
    assert_eq!(
        s.fx.count("SELECT revision FROM media_assets WHERE asset_id = 1"),
        1
    );

    // 같은 반환값을 다시 기록하면 멱등(행 수 그대로), 세대만 오른다. 다른 경로로 옮기면 비게 된 옛 노드가 정리된다
    s.fx.exec(&format!(
        "UPDATE plugin_tasks SET status = 'pending' WHERE task_id = {}",
        s.task
    ));
    s.record(good()).unwrap();
    assert_eq!(s.rows(), (2, 1, 1));
    assert_eq!(s.fx.count("SELECT generation FROM plugin_struct_gens"), 2);
    s.fx.exec(&format!(
        "UPDATE plugin_tasks SET status = 'pending' WHERE task_id = {}",
        s.task
    ));
    s.record(json!({"path": [{"key": "other", "title": "Other"}]}))
        .unwrap();
    assert_eq!(
        s.rows(),
        (1, 1, 1),
        "빈 노드 bb/s01·bb 가 정리되고 other 만 남는다"
    );
    // null = 구성 밖: 소속은 node NULL
    s.fx.exec(&format!(
        "UPDATE plugin_tasks SET status = 'pending' WHERE task_id = {}",
        s.task
    ));
    s.record(Value::Null).unwrap();
    assert_eq!(
        s.fx.count("SELECT COUNT(*) FROM plugin_struct_members WHERE node_id IS NULL"),
        1
    );
    assert_eq!(s.fx.count("SELECT COUNT(*) FROM plugin_struct_nodes"), 0);
}

#[test]
fn t_pstruct_33_invalid_outputs_write_nothing_and_leave_the_task_pending() {
    // Arrange
    let s = Setup::new();
    let step = || json!({"key": "a", "title": "A"});
    let cases = [
        ("too deep", json!({"path": [step(), step(), step()]})),
        ("empty path", json!({"path": []})),
        ("empty object", json!({})),
        (
            "confidence out of range",
            json!({"path": [step()], "confidence": 1.5}),
        ),
        ("unknown field", json!({"path": [step()], "extra": 1})),
        (
            "unknown step field",
            json!({"path": [{"key": "a", "title": "A", "x": 1}]}),
        ),
        (
            "control char in key",
            json!({"path": [{"key": "a\u{1f}b", "title": "A"}]}),
        ),
        ("float sort", json!({"path": [step()], "sort": 1.5})),
        ("array", json!([1])),
    ];

    // Act / Assert
    for (name, out) in cases {
        let e = s.record(out).unwrap_err();
        assert!(matches!(e, RecordError::OutputInvalid(_)), "{name}: {e:?}");
        s.assert_untouched();
    }
    // max_depth 는 manifest 값을 따른다 (2 는 통과, 1 은 거부)
    let r = s.fx.gw.record_structure_output(
        PLUGIN,
        "tv",
        s.asset,
        good(),
        Completion {
            task_id: s.task,
            processed_rev: 1,
        },
        StructOpts {
            max_depth: 1,
            shape: None,
        },
        soon(),
    );
    assert!(matches!(r, Err(RecordError::OutputInvalid(_))));
    s.assert_untouched();
}

#[test]
fn t_pstruct_34_node_quota_is_enforced_for_new_nodes_only_and_rolls_back() {
    // Arrange — 구성에 이미 노드 200,000개
    let s = Setup::new();
    s.fx.exec(&format!("INSERT OR IGNORE INTO plugin_providers (plugin_ref, name) SELECT plugin_ref, 'tv' FROM plugins WHERE plugin_id = '{PLUGIN}'"));
    s.fx.exec(&format!(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 200000)
         INSERT INTO plugin_struct_nodes (plugin_ref, provider_ref, parent_id, depth, key_path, title, updated_at)
         SELECT p.plugin_ref, v.provider_ref, NULL, 1, 'k' || n.i, 't', 0
         FROM n, plugins p JOIN plugin_providers v USING (plugin_ref) WHERE p.plugin_id = '{PLUGIN}' AND v.name = 'tv'"
    ));

    // Act / Assert — 새 노드는 거부(전부 롤백), 기존 노드 재사용은 통과
    let e = s
        .record(json!({"path": [{"key": "brand-new", "title": "N"}]}))
        .unwrap_err();
    assert_eq!(e, RecordError::QuotaExceeded);
    assert_eq!(s.fx.count("SELECT COUNT(*) FROM plugin_struct_members"), 0);
    assert_eq!(s.task_row(), ("pending".into(), 0));
    s.record(json!({"path": [{"key": "k7", "title": "t"}]}))
        .unwrap();
    assert_eq!(s.fx.count("SELECT COUNT(*) FROM plugin_struct_members"), 1);
}

#[test]
fn t_pstruct_35_task_gone_not_installed_and_inactive_asset_roll_everything_back() {
    // TaskGone — 작업 행이 없으면 노드·소속도 남기지 않는다
    let s = Setup::new();
    s.fx.exec(&format!(
        "DELETE FROM plugin_tasks WHERE task_id = {}",
        s.task
    ));
    assert_eq!(s.record(good()).unwrap_err(), RecordError::TaskGone);
    assert_eq!(s.rows(), (0, 0, 0));
    let _ = &s.plugin;

    // NotInstalled
    let s = Setup::new();
    s.fx.exec(&format!(
        "DELETE FROM settings WHERE key = 'plugin_installed:{PLUGIN}'"
    ));
    assert_eq!(s.record(good()).unwrap_err(), RecordError::NotInstalled);
    assert_eq!(s.rows(), (0, 0, 0));
    assert_eq!(s.task_row(), ("pending".into(), 0));

    // AssetInactive
    let s = Setup::new();
    s.fx.exec(&format!(
        "UPDATE media_assets SET status = 'deleted' WHERE asset_id = {}",
        s.asset
    ));
    assert_eq!(s.record(good()).unwrap_err(), RecordError::AssetInactive);
    assert_eq!(s.rows(), (0, 0, 0));
    assert_eq!(s.task_row(), ("pending".into(), 0));
}
