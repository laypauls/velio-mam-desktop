//! `meta.status` 와 "동의 전 `meta.search` 거부" (T-tmdb-gw-st-01 ~ 04) — 실제 SQLite, 게이트(동의·키) ON 상태에서 `meta.tmdb` 허용만 다르게 한다.
//!
//! 분류: Business rule(권한 단계가 미스 기록보다 먼저 — 동의 전에는 요청·미스 0) / Happy(허용 true) / Validation(params·비활성)
//! / Concurrency(허용 갱신 뒤 같은 호출의 결과가 바뀐다)

use crate::common::*;
use crate::meta_support::*;
use mam_plugin_manifest::Permission as Perm;
use serde_json::{Value, json};

fn without_tmdb() -> Vec<Perm> {
    ALL_PERMS
        .into_iter()
        .filter(|p| !p.is_consent_granted())
        .collect()
}

fn status(
    m: &MetaFx,
    plugin: &mam_plugin_manifest::PluginId,
) -> Result<Value, mam_plugin_host::HostError> {
    m.fx.call(plugin, &[1], "meta.status", json!({}))
}

#[test]
fn t_tmdb_gw_st_01_before_consent_meta_search_is_denied_at_the_permission_stage_and_records_nothing()
 {
    // Arrange — 선언했지만 허용하지 않은 플러그인 + 게이트(동의·키) ON: 거부 이유는 오직 권한 단계여야 한다
    let m = MetaFx::new();
    let plugin = m.fx.plugin(
        P,
        &ALL_PERMS,
        Some(&granted_json(&without_tmdb())),
        Some("true"),
    );
    m.open_gate();
    m.fx.add_folder("Shows");
    let asset = m.fx.add_asset("video", "Shows/The Forest/E01.mkv");

    // Act
    let r = m.fx.call(
        &plugin,
        &[asset],
        "meta.search",
        json!({"assetId": asset, "query": "forest"}),
    );

    // Assert — permission_denied, 메모리 미스 0, DB 요청·대기 행 0, TMDB 호출 0
    assert_eq!(Fx::err_code(r), "permission_denied");
    assert!(m.svc.miss().is_empty());
    assert_eq!(
        m.fx.count(
            "SELECT (SELECT COUNT(*) FROM tmdb_requests) + (SELECT COUNT(*) FROM tmdb_waiters)"
        ),
        0
    );
    assert_eq!(m.calls(), 0);
}

#[test]
fn t_tmdb_gw_st_02_meta_status_reports_whether_meta_tmdb_is_granted() {
    // Arrange
    let m = MetaFx::new();
    let denied = m.fx.plugin(
        "com.example.denied",
        &ALL_PERMS,
        Some(&granted_json(&without_tmdb())),
        Some("true"),
    );
    let allowed = m.fx.plugin(
        "com.example.allowed",
        &ALL_PERMS,
        Some(&granted_json(&ALL_PERMS)),
        Some("true"),
    );
    // 선언하지 않은 플러그인 — 허용 행에 있어도 유효 권한은 선언 ∩ 허용이라 false
    let undeclared = m.fx.plugin(
        "com.example.undeclared",
        &without_tmdb(),
        Some(&granted_json(&ALL_PERMS)),
        Some("true"),
    );

    // Act
    let (d, a, u) = (
        status(&m, &denied),
        status(&m, &allowed),
        status(&m, &undeclared),
    );

    // Assert — 권한 없이 부를 수 있고, 네트워크·미스 기록 없음
    assert_eq!(d.unwrap(), json!({"granted": false}));
    assert_eq!(a.unwrap(), json!({"granted": true}));
    assert_eq!(u.unwrap(), json!({"granted": false}));
    assert!(m.svc.miss().is_empty());
    assert_eq!(m.calls(), 0);
}

#[test]
fn t_tmdb_gw_st_03_meta_status_rejects_params_and_inactive_plugins_and_writes_nothing() {
    // Arrange
    let m = MetaFx::new();
    let on = m.plugin();
    let off = m.fx.plugin(
        "com.example.off",
        &ALL_PERMS,
        Some(&granted_json(&ALL_PERMS)),
        Some("false"),
    );
    let before = m.write_footprint();

    // Act / Assert — params 는 비어 있어야 한다 (null 은 허용)
    assert_eq!(status(&m, &on).unwrap(), json!({"granted": true}));
    assert_eq!(
        m.fx.call(&on, &[1], "meta.status", Value::Null).unwrap(),
        json!({"granted": true})
    );
    for bad in [json!({"x": 1}), json!([]), json!("a")] {
        assert_eq!(
            Fx::err_code(m.fx.call(&on, &[1], "meta.status", bad)),
            "bad_request"
        );
    }
    // 비활성 플러그인은 값을 알려 주지 않는다
    assert!(status(&m, &off).is_err());
    assert_eq!(m.write_footprint(), before, "meta.status must not write");
}

#[test]
fn t_tmdb_gw_st_04_meta_status_follows_a_grant_refresh() {
    // Arrange — 처음엔 미허용
    let m = MetaFx::new();
    let plugin = m.fx.plugin(
        P,
        &ALL_PERMS,
        Some(&granted_json(&without_tmdb())),
        Some("true"),
    );
    assert_eq!(status(&m, &plugin).unwrap(), json!({"granted": false}));

    // Act — 동의가 허용 행을 바꾸고 레지스트리를 다시 읽는다
    m.fx.set_settings(P, Some("true"), Some(&granted_json(&ALL_PERMS)));
    m.fx.gw
        .grants()
        .refresh(&m.fx.pool, &plugin, soon())
        .unwrap();

    // Assert
    assert_eq!(status(&m, &plugin).unwrap(), json!({"granted": true}));
}

#[test]
fn t_tmdb_gw_st_05_core_consent_constant_matches_the_permission_string() {
    // Arrange / Act / Assert — mam-core 는 manifest crate 를 의존하지 않아 문자열 상수를 쓴다 (어긋나면 동의가 허용을 못 바꾼다)
    assert_eq!(mam_core::tmdb::META_TMDB, Perm::MetaTmdb.as_str());
}
