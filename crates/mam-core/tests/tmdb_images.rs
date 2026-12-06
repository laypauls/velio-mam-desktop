//! TMDB 포스터·이미지 수명·철회 시험 (T-tmdb-img-01~05, T-tmdb-revoke-01~02) — 스텁 HTTP·`ImageFetcher`, 실제 SQLite·임시 plugin-data.
//!
//! 분류: Happy(linked → 상세 → 포스터) / Validation(원천 식별자 거부) / Business rule(같은 바이트 두 식별자·철회·캐시 비우기·원본 보호) /
//! Time(만료·180일)

use std::fs;
use std::time::SystemTime;

use mam_core::plugin_files::images::{ImageError, ImageId};
use mam_core::tmdb::reqspec::{self, NodeRef};
use mam_core::tmdb::{ConsentChange, GateState, TmdbImageSource};
use mam_db::tmdb::MediaType;
use mam_db::tmdb::cache::cache_get;
use mam_db::tmdb::links::{LinkState, link_upsert_auto};
use mam_db::tmdb::requests::ReqState;
use mam_db::{Priority, plugin_registry};

use crate::plugin_image_support::png;
use crate::tmdb_support::{P, Q, TmdbEnv, body, ok};

const IMG: &str = "https://image.tmdb.org/t/p/w342";

/// 1단 노드 연결(자동)과 그 노드 기원 상세 요청(deferred)을 심는다
fn seed_node(env: &TmdbEnv, key: &str, state: LinkState, media: MediaType, id: i64) -> NodeRef {
    let (key2, node) = (
        key.to_owned(),
        NodeRef {
            p: "series".into(),
            k: key.to_owned(),
        },
    );
    let spec = reqspec::detail(media, id, "ko-KR", Some(&node), false).unwrap();
    let now = mam_db::Clock::now_ms(&*env.clock);
    env.pool
        .write(Priority::High, move |c| {
            let pr = plugin_registry::ensure(c, P).unwrap();
            let vr = plugin_registry::ensure_provider(c, pr, "series")?;
            link_upsert_auto(c, pr, vr, &key2, state, Some((media, id)), now)?;
            spec.insert(c, pr, ReqState::Deferred, now, now)?;
            Ok(())
        })
        .unwrap();
    node
}

fn poster_id(env: &TmdbEnv, key: &str) -> Option<String> {
    let (pr, key) = (env.plugin_ref(P), key.to_owned());
    env.pool
        .read(|c| Ok(cache_get(c, pr, &key)?.and_then(|r| r.poster_image_id)))
        .unwrap()
}

fn tv_detail(env: &TmdbEnv, id: i64, poster: &str) {
    env.http.set(
        &format!("/3/tv/{id}"),
        None,
        ok(body::detail_tv(id, "왕좌의 게임", "줄거리", Some(poster))),
    );
}

fn image_files(env: &TmdbEnv) -> Vec<String> {
    let dir = env.images.layout().images_dir(P).unwrap();
    let mut v: Vec<String> = fs::read_dir(dir)
        .map(|it| {
            it.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

#[test]
fn t_tmdb_img_01_linked_node_gets_detail_then_one_w342_poster_and_review_nodes_get_none() {
    // Arrange: 게이트 ON, linked 노드 1개 + review 노드 1개
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    seed_node(&env, "got", LinkState::Linked, MediaType::Tv, 1399);
    seed_node(&env, "maybe", LinkState::Review, MediaType::Tv, 2000);
    tv_detail(&env, 1399, "/abc.jpg");
    tv_detail(&env, 2000, "/def.jpg");
    env.fetcher
        .set(&format!("{IMG}/abc.jpg"), Ok(png(40, 60, [200, 10, 10])));
    env.fetcher
        .set(&format!("{IMG}/def.jpg"), Ok(png(40, 60, [10, 200, 10])));

    // Act
    env.core.tick();

    // Assert: 상세 캐시 2건, 포스터는 linked 쪽 1장 (w342)
    assert_eq!(
        env.count("SELECT COUNT(*) FROM tmdb_cache WHERE kind = 'tv'"),
        2
    );
    assert_eq!(env.fetcher.calls(), 1, "review 노드는 포스터 요청 0");
    let id = poster_id(&env, "d1:tv:1399:ko-KR").expect("poster id recorded");
    assert_eq!(poster_id(&env, "d1:tv:2000:ko-KR"), None);
    let rows = env.count(
        "SELECT COUNT(*) FROM plugin_images WHERE source = 'tmdb' AND source_ref = 'w342/abc.jpg'",
    );
    assert_eq!(rows, 1);
    assert_eq!(image_files(&env), vec![format!("{id}.webp")]);
    assert_eq!(env.count("SELECT COUNT(*) FROM tmdb_requests"), 0);
    assert!(env.changed.lock().unwrap().iter().all(|p| p == P));
}

#[test]
fn t_tmdb_img_02_image_source_accepts_only_whitelisted_sizes_and_file_names() {
    // Arrange
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    env.fetcher
        .set(&format!("{IMG}/a.jpg"), Ok(png(8, 8, [1, 2, 3])));

    // Act / Assert: 거부 → fetch 0
    let too_long = format!("w342/{}.jpg", "a".repeat(65));
    for bad in [
        "original/a.jpg",
        "w342/../x.jpg",
        "w342/a.svg",
        "w999/a.jpg",
        "w342/a.jpg?x=1",
        "w342//a.jpg",
        "w342/a b.jpg",
        "a.jpg",
        "w342/",
        "/w342/a.jpg",
        too_long.as_str(),
        "w342/한글.jpg",
        "w342/a.JPG",
    ] {
        assert!(
            matches!(
                env.images.fetch_and_store(P, "tmdb", bad),
                Err(ImageError::InvalidRef)
            ),
            "should reject {bad:?}"
        );
    }
    assert_eq!(env.fetcher.calls(), 0);

    // 허용 형태는 호스트가 조립한 URL (image.tmdb.org/t/p/...)
    use mam_core::plugin_files::images::ImageSource;
    for ok_ref in ["w185/a.jpg", "w342/a_B-9.jpeg", "w500/a.png", "w342/a.webp"] {
        assert_eq!(
            TmdbImageSource.resolve(ok_ref).unwrap().as_str(),
            format!("https://image.tmdb.org/t/p/{ok_ref}")
        );
    }
    assert!(env.images.fetch_and_store(P, "tmdb", "w342/a.jpg").is_ok());
    assert_eq!(env.fetcher.calls(), 1);
}

#[test]
fn t_tmdb_img_03_two_poster_paths_with_the_same_bytes_share_one_image_and_are_never_refetched() {
    // Arrange: 두 작품이 서로 다른 poster_path 로 같은 바이트
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    seed_node(&env, "n1", LinkState::Linked, MediaType::Tv, 1);
    seed_node(&env, "n2", LinkState::Linked, MediaType::Tv, 2);
    tv_detail(&env, 1, "/a.jpg");
    tv_detail(&env, 2, "/b.jpg");
    let same = png(30, 30, [90, 90, 200]);
    env.fetcher.set(&format!("{IMG}/a.jpg"), Ok(same.clone()));
    env.fetcher.set(&format!("{IMG}/b.jpg"), Ok(same));

    // Act
    env.core.tick();

    // Assert: 같은 image_id, 행·파일은 1개
    let (x, y) = (
        poster_id(&env, "d1:tv:1:ko-KR").unwrap(),
        poster_id(&env, "d1:tv:2:ko-KR").unwrap(),
    );
    assert_eq!(x, y);
    assert_eq!(
        env.count("SELECT COUNT(*) FROM plugin_images WHERE source = 'tmdb'"),
        1
    );
    assert_eq!(env.fetcher.calls(), 2);

    // Act: 보수 패스·워커를 다시 돌려도 (두 번째 식별자는 find_by_source 로 못 찾지만) 다시 받지 않는다
    let report = env.core.repair();
    env.core.tick();
    env.advance(11 * 60_000);
    env.core.repair();
    env.core.tick();

    // Assert
    assert_eq!(report.poster, 0);
    assert_eq!(
        env.fetcher.calls(),
        2,
        "image_id 로 확인하므로 추가 fetch 0"
    );
}

#[test]
fn t_tmdb_img_04_expiry_deletes_unreferenced_images_and_180_day_old_images_are_refetched_by_repair()
{
    // Arrange: 캐시 행 두 개가 같은 이미지를 참조
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    seed_node(&env, "n1", LinkState::Linked, MediaType::Tv, 1);
    seed_node(&env, "n2", LinkState::Linked, MediaType::Tv, 2);
    tv_detail(&env, 1, "/a.jpg");
    tv_detail(&env, 2, "/b.jpg");
    let bytes = png(30, 30, [5, 90, 200]);
    env.fetcher.set(&format!("{IMG}/a.jpg"), Ok(bytes.clone()));
    env.fetcher.set(&format!("{IMG}/b.jpg"), Ok(bytes));
    env.core.tick();
    let shared = poster_id(&env, "d1:tv:1:ko-KR").unwrap();
    let pr = env.plugin_ref(P);
    let now = mam_db::Clock::now_ms(&*env.clock);

    // Act 1: 한 행만 만료 — 다른 캐시가 참조하므로 이미지는 유지
    env.exec(&format!("UPDATE tmdb_cache SET expires_at = {now}, refresh_after = {now} WHERE cache_key = 'd1:tv:1:ko-KR'"));
    let r1 = env.core.cleanup();
    assert_eq!(r1.cache_rows, 1);
    assert_eq!(
        env.count("SELECT COUNT(*) FROM plugin_images WHERE source = 'tmdb'"),
        1
    );
    assert_eq!(image_files(&env).len(), 1);

    // Act 2: 마지막 참조도 만료 → 행·파일 삭제
    env.exec(&format!("UPDATE tmdb_cache SET expires_at = {now}, refresh_after = {now} WHERE cache_key = 'd1:tv:2:ko-KR'"));
    let r2 = env.core.cleanup();
    assert_eq!((r2.cache_rows, r2.images), (1, 1));
    assert_eq!(
        env.count("SELECT COUNT(*) FROM plugin_images WHERE source = 'tmdb'"),
        0
    );
    assert!(image_files(&env).is_empty());

    // Arrange: 다시 받아 둔다 (상세 요청 → 포스터)
    seed_node(&env, "n1", LinkState::Linked, MediaType::Tv, 1);
    env.advance(1_000);
    env.core.tick();
    let first = poster_id(&env, "d1:tv:1:ko-KR").unwrap();
    assert_eq!(first, shared);
    let fetched = env.fetcher.calls();

    // Act 3: 이미지만 180일 + 1ms 지남 (캐시는 아직 유효)
    env.exec(&format!(
        "UPDATE plugin_images SET fetched_at = {} WHERE plugin_ref = {pr}",
        now - 180 * 86_400_000 - 5_000
    ));
    env.exec("UPDATE tmdb_cache SET expires_at = expires_at + 400000000000, refresh_after = refresh_after + 400000000000");
    let r3 = env.core.cleanup();

    // Assert: 이미지 삭제 + 참조 NULL
    assert_eq!(r3.images, 1);
    assert_eq!(poster_id(&env, "d1:tv:1:ko-KR"), None);
    assert!(image_files(&env).is_empty());

    // Act 4: 보수 패스가 다시 받는다
    let rep = env.core.repair();
    // 포스터 1건(작품 1) + 앞에서 만료돼 지워진 작품 2 의 상세 1건(연결은 남아 있다)
    assert_eq!((rep.poster, rep.detail), (1, 1));
    env.core.tick();
    assert_eq!(
        poster_id(&env, "d1:tv:1:ko-KR").as_deref(),
        Some(shared.as_str())
    );
    assert_eq!(
        poster_id(&env, "d1:tv:2:ko-KR").as_deref(),
        Some(shared.as_str())
    );
    assert_eq!(env.fetcher.calls(), fetched + 2);
    assert!(ImageId::parse(&shared).is_some());
}

#[test]
fn t_tmdb_img_05_originals_are_untouched_by_every_flow() {
    // Arrange: 사용자 원본 흉내 파일(관리 폴더 밖 임시 폴더) — TMDB 흐름은 이 파일을 열지도 않는다
    let (env, _) = TmdbEnv::new();
    let fixture = env.root.parent().unwrap().join("original.mkv");
    fs::write(&fixture, b"original media bytes").unwrap();
    let before = (
        fs::read(&fixture).unwrap(),
        fs::metadata(&fixture).unwrap().modified().unwrap(),
    );
    env.open_gate();
    seed_node(&env, "n1", LinkState::Linked, MediaType::Tv, 1);
    tv_detail(&env, 1, "/a.jpg");
    env.fetcher
        .set(&format!("{IMG}/a.jpg"), Ok(png(20, 20, [1, 1, 1])));

    // Act: 조회·포스터·정리·보수·철회·캐시 비우기
    env.core.tick();
    env.core.repair();
    env.core.cleanup();
    env.service.clear_cache(P).unwrap();
    env.service.set_consent(P, false).unwrap();

    // Assert
    let after = (
        fs::read(&fixture).unwrap(),
        fs::metadata(&fixture).unwrap().modified().unwrap(),
    );
    assert_eq!(before, after);
    assert!(after.1 <= SystemTime::now());
}

fn bulk_state(env: &TmdbEnv) {
    // 자동 연결 2 + 사용자 고정 1 + 시즌/회차 번호 + 검색·상세 캐시 + 이미지 + 요청·대기
    seed_node(env, "auto1", LinkState::Linked, MediaType::Tv, 1);
    seed_node(env, "auto2", LinkState::Review, MediaType::Movie, 2);
    tv_detail(env, 1, "/a.jpg");
    env.http.set(
        "/3/movie/2",
        None,
        ok(body::detail_movie(2, "영화", "o", None)),
    );
    env.http.set(
        "/3/search/multi",
        None,
        ok(body::multi(vec![body::movie(2, "영화", "2000-01-01")])),
    );
    env.fetcher
        .set(&format!("{IMG}/a.jpg"), Ok(png(20, 20, [9, 9, 9])));
    let asset = env.asset();
    env.miss_search(P, "숲", "ko-KR", asset);
    env.core.flush();
    env.advance(21_000);
    env.core.tick();
    let (pr, now) = (env.plugin_ref(P), mam_db::Clock::now_ms(&*env.clock));
    env.pool
        .write(Priority::High, move |c| {
            let vr = plugin_registry::ensure_provider(c, pr, "series")?;
            mam_db::tmdb::links::link_set_user(
                c,
                pr,
                vr,
                "pinned",
                Some((MediaType::Tv, 99)),
                now,
            )?;
            mam_db::tmdb::refs::season_ref_upsert(c, pr, vr, "pinned\u{1f}s2", 2, now)?;
            mam_db::tmdb::refs::episode_ref_upsert(c, pr, vr, asset, 2, Some(3), now)?;
            // 아직 남아 있는 대기 요청·대기 자산
            let spec = reqspec::search("ko-KR", "대기").unwrap();
            spec.insert(c, pr, ReqState::Deferred, now, now)?;
            mam_db::tmdb::waiters::waiter_insert(c, pr, &spec.key, asset, now)?;
            Ok(())
        })
        .unwrap();
}

#[test]
fn t_tmdb_revoke_01_revoking_consent_deletes_derived_data_and_files_but_keeps_pinned_links_and_numbers()
 {
    // Arrange: 데이터가 쌓인 상태 + 다른 플러그인 Q 의 데이터
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    bulk_state(&env);
    env.install(Q);
    let qr = env.plugin_ref(Q);
    env.exec(&format!(
        "INSERT INTO tmdb_cache (plugin_ref, cache_key, kind, status, body, fetched_at, refresh_after, expires_at)
         VALUES ({qr}, 's1:multi:ko-KR:q', 'search', 'ok', '{{\"results\":[]}}', 1, 2, 3);
         INSERT INTO plugin_providers (plugin_ref, name) VALUES ({qr}, 'series');
         INSERT INTO tmdb_links (plugin_ref, provider_ref, key_path, origin, state, updated_at)
           SELECT {qr}, provider_ref, 'qk', 'auto', 'unlinked', 1 FROM plugin_providers WHERE plugin_ref = {qr}"
    ));
    assert!(env.count("SELECT COUNT(*) FROM tmdb_cache") >= 3);
    assert_eq!(image_files(&env).len(), 1);
    env.miss_search(P, "버퍼", "ko-KR", 1);

    // Act
    let change = env.service.set_consent(P, false).unwrap();

    // Assert: 파생 데이터 삭제 (이미지 행·파일 포함)
    let ConsentChange::Revoked { rows, files } = change else {
        panic!("expected revoke")
    };
    assert!(rows >= 6 && files == 1, "rows {rows} files {files}");
    let pr = env.plugin_ref(P);
    for table in ["tmdb_cache", "tmdb_requests", "tmdb_waiters"] {
        assert_eq!(
            env.count(&format!(
                "SELECT COUNT(*) FROM {table} WHERE plugin_ref = {pr}"
            )),
            0,
            "{table}"
        );
    }
    assert_eq!(
        env.count(&format!(
            "SELECT COUNT(*) FROM tmdb_links WHERE plugin_ref = {pr} AND origin = 'auto'"
        )),
        0
    );
    assert_eq!(
        env.count("SELECT COUNT(*) FROM plugin_images WHERE source = 'tmdb'"),
        0
    );
    assert!(image_files(&env).is_empty());
    assert!(env.miss.is_empty(), "미스 버퍼도 비운다");
    // 사용자 고정 연결·시즌/회차 번호는 유지
    assert_eq!(
        env.count(&format!(
            "SELECT COUNT(*) FROM tmdb_links WHERE plugin_ref = {pr} AND origin = 'user'"
        )),
        1
    );
    assert_eq!(
        env.count(&format!(
            "SELECT COUNT(*) FROM tmdb_season_refs WHERE plugin_ref = {pr}"
        )),
        1
    );
    assert_eq!(
        env.count(&format!(
            "SELECT COUNT(*) FROM tmdb_episode_refs WHERE plugin_ref = {pr}"
        )),
        1
    );
    // 동의 행 삭제 + 게이트 닫힘
    assert_eq!(
        env.count(
            "SELECT COUNT(*) FROM settings WHERE key = 'plugin_meta_consent:com.example.tmdbmap'"
        ),
        0
    );
    assert!(matches!(
        env.gate.state(P, &|_| true),
        GateState::ConsentMissing
    ));
    // 다른 플러그인은 불변
    assert_eq!(
        env.count(&format!(
            "SELECT COUNT(*) FROM tmdb_cache WHERE plugin_ref = {qr}"
        )),
        1
    );
    assert_eq!(
        env.count(&format!(
            "SELECT COUNT(*) FROM tmdb_links WHERE plugin_ref = {qr}"
        )),
        1
    );
    // 이후 워커는 아무것도 보내지 않는다
    let calls = env.http.count();
    env.advance(3_600_000);
    env.core.tick();
    assert_eq!(env.http.count(), calls);
}

#[test]
fn t_tmdb_revoke_02_clear_cache_removes_responses_and_images_but_keeps_links_numbers_and_requests()
{
    // Arrange
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    bulk_state(&env);
    let pr = env.plugin_ref(P);
    let q = |t: &str| env.count(&format!("SELECT COUNT(*) FROM {t} WHERE plugin_ref = {pr}"));
    let (links, seasons, reqs) = (q("tmdb_links"), q("tmdb_season_refs"), q("tmdb_requests"));

    // Act
    let report = env.service.clear_cache(P).unwrap();

    // Assert
    assert!(report.rows >= 3 && report.files == 1);
    assert_eq!(
        (
            q("tmdb_cache"),
            q("tmdb_links"),
            q("tmdb_season_refs"),
            q("tmdb_requests")
        ),
        (0, links, seasons, reqs)
    );
    assert!(image_files(&env).is_empty());
    assert!(
        matches!(env.gate.state(P, &|_| true), GateState::Open(_)),
        "동의·키는 그대로"
    );
}
