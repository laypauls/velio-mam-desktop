//! 기본 플러그인 `bundled-plugins/series-mapper` 시험 1/2 (T-pseries-01 ~ 05) — 저장소의 실제 폴더를 실제 설치 경로
//! (`inspect_dir` -> `install`)로 설치하고, **실제 QuickJS 워커**가 합성 코퍼스 전체를 돌린다.
//! 호스트 쪽은 사례 입력을 그대로 돌려주는 대역(`StubApi`)이라 코퍼스 194건 × 구성 2개를 모두 실행할 수 있다.
//! 실제 게이트웨이·DB 를 거치는 경로(`asset.get`/`asset.siblings`/기록)는 `sample_series_pipeline.rs`.
//!
//! 분류: Happy(설치·정확도 목표) / Boundary(NFC·NFD, 호출당 호스트 호출 수, 최악 경로 시간) / Business rule(스냅샷 일치) /
//! External(`siblings` 오류 코드). 원본 보호: 번들 폴더의 내용·수정 시각 불변.
//! 시간 측정은 `--nocapture` 로 보인다(`T-pseries-05`: 하드웨어·데이터 규모는 결과 문서에 적는다).

use crate::common_integ::Integ;
use crate::common_rt::{EN, file_list, snapshot, worker_exe};

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mam_plugin_host::{
    CallCx, HostApi, HostConfig, HostError, InvokeKind, InvokeScope, PluginHost, SystemClock,
};
use mam_plugin_manifest::parse_manifest;
use mam_plugin_runtime::{InstallChange, Permission, PluginStatus, ProviderKind};
use serde_json::{Value, json};

pub const ID: &str = "app.velio.series-mapper";
/// 구성은 하나 — TV·영화를 구분하지 않는다(2.0.0). 코퍼스 사례의 `kind`(tv|movie)는 지표 구분용일 뿐이다.
pub const PROVIDERS: [&str; 1] = ["series"];
/// 제공자 호출 1회당 호스트 호출 상한 — `settings.get` + `asset.get` + `asset.siblings` (4.0.0 에서 `meta.status` 가 없어졌다)
pub const HOST_CALL_BUDGET: usize = 3;

pub fn bundle_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("bundled-plugins")
        .join("series-mapper")
}

/// 번들 manifest 의 버전 — 설치 시 `expected_version` 에 쓴다 (버전 리터럴을 박지 않는다)
pub fn bundle_version() -> String {
    read_json(&bundle_dir().join("plugin.json"))["version"]
        .as_str()
        .unwrap()
        .to_owned()
}

pub fn perms() -> Vec<String> {
    ["asset.read.metadata", "asset.read.location"]
        .map(String::from)
        .to_vec()
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap().replace("\r\n", "\n")).unwrap()
}

/// `(파일 이름, 사례 목록)` — 코퍼스 파일 이름순
pub fn corpus() -> Vec<(String, Vec<Value>)> {
    let dir = bundle_dir().join("test").join("corpus");
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    files
        .iter()
        .map(|p| {
            let v = read_json(p);
            (
                p.file_name().unwrap().to_string_lossy().into_owned(),
                v["cases"].as_array().unwrap().clone(),
            )
        })
        .collect()
}

/// 사례 id -> `{tv, movies}` 스냅샷 (V8 하네스가 쓴 기준)
pub fn snapshots() -> BTreeMap<String, Value> {
    let dir = bundle_dir().join("test").join("snapshots");
    let mut out = BTreeMap::new();
    for e in fs::read_dir(dir).unwrap() {
        let v = read_json(&e.unwrap().path());
        for (k, v) in v.as_object().unwrap() {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

/// 사례 입력을 그대로 돌려주는 호스트 대역 — `asset.get`·`asset.siblings` 만 안다
struct StubApi {
    current: Mutex<Value>,
    calls: AtomicUsize,
    /// `settings.get` 응답 `(values, revision)` — `None` 이면 구 호스트처럼 `unknown_method`
    settings: Mutex<Option<(Value, String)>>,
    /// 받은 `settings.get` params (순서대로)
    settings_params: Mutex<Vec<Value>>,
    /// `ifRevision` 를 모르는 구 호스트처럼 그 params 를 `bad_request` 로 거절한다
    reject_if_revision: std::sync::atomic::AtomicBool,
}

/// 기본(빈) 설정의 revision — 실제 호스트도 선언한 플러그인에는 기본값 해시를 준다
const DEFAULT_REVISION: &str = "0123456789abcdef";

impl HostApi for StubApi {
    fn call(&self, _cx: &CallCx<'_>, method: &str, params: Value) -> Result<Value, HostError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let inp = self.current.lock().unwrap().clone();
        match method {
            "settings.get" => {
                self.settings_params.lock().unwrap().push(params.clone());
                if params.get("ifRevision").is_some()
                    && self.reject_if_revision.load(Ordering::SeqCst)
                {
                    return Err(HostError::new("bad_request", "invalid params"));
                }
                let current_settings = self.settings.lock().unwrap().clone();
                match current_settings {
                    // 실제 호스트처럼 `ifRevision` 이 현재 revision 과 같으면 값을 싣지 않는다
                    Some((_, revision))
                        if params["ifRevision"].as_str() == Some(revision.as_str()) =>
                    {
                        Ok(json!({ "unchanged": true, "revision": revision }))
                    }
                    Some((values, revision)) => {
                        Ok(json!({ "values": values, "revision": revision }))
                    }
                    None => Err(HostError::new("unknown_method", "unknown method")),
                }
            }
            "asset.get" => {
                let mut info = json!({
                    "assetId": params["assetId"], "mediaType": "video", "status": "active",
                    "availability": "online", "presence": "present",
                    "fileName": inp["fileName"], "sizeBytes": inp.get("sizeBytes").cloned().unwrap_or(Value::Null),
                });
                if let Some(rel) = inp.get("relPath") {
                    info["relPath"] = rel.clone();
                }
                Ok(info)
            }
            "asset.siblings" => {
                if let Some(code) = inp.get("siblingsError").and_then(Value::as_str) {
                    return Err(HostError::new(code, "denied"));
                }
                let items: Vec<Value> = inp
                    .get("siblings")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        json!({
                            "assetId": 1000 + i, "fileName": s["fileName"],
                            "sizeBytes": s.get("sizeBytes").cloned().unwrap_or(Value::Null),
                            "mediaType": s.get("mediaType").cloned().unwrap_or(json!("video")),
                        })
                    })
                    .collect();
                Ok(
                    json!({ "items": items, "truncated": inp.get("truncated").and_then(Value::as_bool).unwrap_or(false) }),
                )
            }
            _ => Err(HostError::new("unknown_method", "unknown method")),
        }
    }
}

/// 실제 QuickJS 워커 위에서 번들 `main.js` 를 돌리는 실행기
pub struct Runner {
    host: PluginHost,
    api: Arc<StubApi>,
}

impl Runner {
    pub fn new(main_js: String, cpu_ms: u64) -> Self {
        let id = parse_manifest(&fs::read_to_string(bundle_dir().join("plugin.json")).unwrap())
            .unwrap()
            .id;
        let api = Arc::new(StubApi {
            current: Mutex::new(Value::Null),
            calls: AtomicUsize::new(0),
            settings: Mutex::new(Some((json!({}), DEFAULT_REVISION.to_owned()))),
            settings_params: Mutex::new(Vec::new()),
            reject_if_revision: std::sync::atomic::AtomicBool::new(false),
        });
        let mut cfg = HostConfig::new(worker_exe(), main_js);
        cfg.limits.cpu_ms = cpu_ms;
        let host = PluginHost::new(id, cfg, Arc::clone(&api) as _, Arc::new(SystemClock));
        Self { host, api }
    }

    /// 다음 호출부터 `settings.get` 이 줄 값 (`None` = `unknown_method`)
    pub fn set_settings(&self, s: Option<(Value, &str)>) {
        *self.api.settings.lock().unwrap() = s.map(|(v, r)| (v, r.to_owned()));
    }

    /// 지금까지 받은 `settings.get` params
    pub fn settings_params(&self) -> Vec<Value> {
        self.api.settings_params.lock().unwrap().clone()
    }

    /// 이후 `ifRevision` 가 든 `settings.get` 을 `bad_request` 로 거절한다 (구 호스트 대역)
    pub fn reject_if_revision(&self, on: bool) {
        self.api.reject_if_revision.store(on, Ordering::SeqCst);
    }

    /// 입력으로 provider 를 한 번 부른다 -> `(출력, 호스트 호출 수, 걸린 시간)`
    pub fn run(&self, provider: &str, input: &Value) -> (Value, usize, Duration) {
        *self.api.current.lock().unwrap() = input.clone();
        self.api.calls.store(0, Ordering::SeqCst);
        let scope = InvokeScope::new(vec![1]).unwrap();
        let t = Instant::now();
        let out = self
            .host
            .invoke(
                InvokeKind::Provider,
                provider,
                json!({ "assetId": 1, "kind": "structure", "revision": 1 }),
                scope,
            )
            .unwrap_or_else(|e| panic!("{provider} failed: {e:?} for {input}"));
        let took = t.elapsed();
        (out, self.api.calls.load(Ordering::SeqCst), took)
    }

    /// 워커 프로세스가 지금까지 쓴 CPU 시간(user + kernel, `GetProcessTimes`) — 벽시계와 달리 부하(다른 프로세스와의 경합)에 영향받지 않는다.
    /// 워커가 아직 없으면 `None`. 해상도는 OS 틱(~15.6 ms)이다.
    pub fn worker_cpu(&self) -> Option<Duration> {
        use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
        use windows_sys::Win32::System::Threading::{
            GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        let mam_plugin_host::HostState::Running { pid } = self.host.state() else {
            return None;
        };
        let ft = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) * 100; // ns
        // SAFETY: 자기가 연 핸들을 읽기 전용으로 질의하고 곧바로 닫는다. FILETIME 은 0 초기화된 출력 버퍼다.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let z = FILETIME {
                dwLowDateTime: 0,
                dwHighDateTime: 0,
            };
            let (mut c, mut e, mut k, mut u) = (z, z, z, z);
            let ok = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u);
            CloseHandle(h);
            (ok != 0).then(|| Duration::from_nanos(ft(k) + ft(u)))
        }
    }

    /// `run` + 그 호출이 워커에서 쓴 CPU 시간
    pub fn run_cpu(&self, provider: &str, input: &Value) -> (Duration, Duration) {
        let before = self
            .worker_cpu()
            .expect("worker is running (warm up first)");
        let (_, _, wall) = self.run(provider, input);
        let after = self.worker_cpu().expect("worker is still running");
        (after.saturating_sub(before), wall)
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.host.shutdown();
    }
}

fn main_js() -> String {
    fs::read_to_string(bundle_dir().join("main.js"))
        .unwrap()
        .replace("\r\n", "\n")
}

#[derive(Default)]
struct Acc {
    ok: u32,
    total: u32,
}

impl Acc {
    fn hit(&mut self, ok: bool) {
        self.total += 1;
        self.ok += u32::from(ok);
    }

    fn rate(&self) -> f64 {
        if self.total == 0 {
            1.0
        } else {
            f64::from(self.ok) / f64::from(self.total)
        }
    }
}

fn key_at(v: &Value, i: usize) -> Option<&str> {
    v["path"].get(i).and_then(|n| n["key"].as_str())
}

#[test]
fn t_pseries_01_installs_the_real_bundle_through_the_real_path_and_copies_only_the_runtime_files() {
    // Arrange
    let it = Integ::new();
    let dir = bundle_dir();
    let before = snapshot(&dir);

    // Act
    let preview = it
        .rt
        .rt
        .inspect_dir(&dir, EN)
        .expect("the bundled manifest must validate");
    let info = it
        .rt
        .rt
        .install(&dir, &preview.id, &preview.version, perms(), EN)
        .expect("install the bundle");

    // Assert — 권한 2개만(4.0.0 은 구성 전용: `meta.tmdb`·비밀 없음 — TMDB 는 app.velio.tmdb), 구성 provider 1개(값은 manifest 그대로), 서명 없음, 새 설치
    assert_eq!(preview.id, ID);
    assert_eq!(
        preview.permissions,
        vec![Permission::AssetReadMetadata, Permission::AssetReadLocation]
    );
    assert!(
        !preview.permissions.iter().any(|p| p.is_consent_granted()),
        "구성 전용 플러그인은 동의 전용 권한을 선언하지 않는다"
    );
    assert!(preview.unsigned && preview.change == InstallChange::Install);
    let by_id: BTreeMap<_, _> = preview
        .providers
        .iter()
        .map(|p| (p.id.as_str(), p))
        .collect();
    assert_eq!(by_id.len(), 1, "one structure provider — no TV/movie split");
    let series = by_id["series"];
    assert!(series.kind == ProviderKind::Structure);
    let t = series.structure.unwrap();
    assert_eq!((t.max_depth, t.min_members, t.uses_siblings), (2, 1, true));
    assert!((t.min_confidence - 0.6).abs() < 1e-9);
    assert_eq!((info.status, info.enabled), (PluginStatus::Ok, true));
    // 설치본에는 manifest·main·로케일·설정 템플릿만 — README·test/·plugin-api.d.ts 는 복사되지 않는다
    assert_eq!(
        file_list(&it.rt.plugins_dir.join(ID).join(&preview.version)),
        vec![
            "l10n/en.json",
            "l10n/ko.json",
            "main.js",
            "plugin.json",
            "settings.json"
        ]
    );
    // 원본 보호 — 내용·수정 시각 불변
    assert_eq!(snapshot(&dir), before);
}

#[test]
fn t_pseries_02_real_quickjs_matches_every_snapshot_and_meets_the_accuracy_targets() {
    // Arrange
    let r = Runner::new(main_js(), 2000);
    let snaps = snapshots();
    let min_conf = 0.6;
    let (mut tv_key, mut tv_season, mut tv_ep, mut movie_key, mut decision, mut review) = (
        Acc::default(),
        Acc::default(),
        Acc::default(),
        Acc::default(),
        Acc::default(),
        Acc::default(),
    );
    let (mut cases, mut diffs, mut too_many_calls) = (0, Vec::new(), Vec::new());
    let before = snapshot(&bundle_dir());

    // Act
    for (_file, group) in corpus() {
        for c in group {
            cases += 1;
            let id = c["id"].as_str().unwrap().to_owned();
            for p in PROVIDERS {
                let (got, calls, _) = r.run(p, &c["input"]);
                if calls > HOST_CALL_BUDGET {
                    too_many_calls.push(format!("{id}/{p}: {calls}"));
                }
                if got != snaps[&id][p] {
                    diffs.push(format!("{id}/{p}: {got} != {}", snaps[&id][p]));
                }
                let exp = &c["expected"][p];
                decision.hit(exp.is_null() == got.is_null());
                if exp.is_null() {
                    continue;
                }
                let key_ok = key_at(&got, 0) == key_at(exp, 0);
                if c["kind"] != "movie" {
                    tv_key.hit(key_ok);
                    tv_season.hit(key_at(&got, 1) == key_at(exp, 1) && !got.is_null());
                    tv_ep.hit(got["sort"] == exp["sort"] && !got.is_null());
                } else {
                    movie_key.hit(key_ok);
                }
                let low = got["confidence"].as_f64().unwrap_or(1.0) < min_conf;
                review.hit(!got.is_null() && low == exp["review"].as_bool().unwrap_or(false));
            }
        }
    }

    // Assert — QuickJS 결과가 V8 스냅샷과 같고, 목표(TV key·회차 95%, 영화 key 90%, 판정 95%, 확인 필요 90%)를 넘는다
    eprintln!(
        "[T-pseries-02] QuickJS cases={cases} tvKey={:.1}% ({}/{}) tvSeason={:.1}% tvEpisode={:.1}% movieKey={:.1}% ({}/{}) decision={:.1}% review={:.1}%",
        tv_key.rate() * 100.0,
        tv_key.ok,
        tv_key.total,
        tv_season.rate() * 100.0,
        tv_ep.rate() * 100.0,
        movie_key.rate() * 100.0,
        movie_key.ok,
        movie_key.total,
        decision.rate() * 100.0,
        review.rate() * 100.0
    );
    assert!(cases >= 150, "{cases}");
    assert!(
        diffs.is_empty(),
        "QuickJS differs from the V8 snapshots:\n{}",
        diffs.join("\n")
    );
    assert!(
        too_many_calls.is_empty(),
        "host calls per provider call > {HOST_CALL_BUDGET} (settings.get + asset.get + asset.siblings): {too_many_calls:?}"
    );
    assert!(tv_key.rate() >= 0.95 && tv_ep.rate() >= 0.95 && tv_season.rate() >= 0.95);
    assert!(movie_key.rate() >= 0.90);
    assert!(decision.rate() >= 0.95 && review.rate() >= 0.90);
    assert_eq!(
        snapshot(&bundle_dir()),
        before,
        "read-only: the bundle is untouched"
    );
}

#[test]
fn t_pseries_03_unicode_normalization_works_in_quickjs_for_nfd_latin_and_hangul_names() {
    // Arrange — 코퍼스의 NFD 사례 (파일 이름이 실제로 분해형이다)
    let r = Runner::new(main_js(), 2000);
    let all: Vec<Value> = corpus().into_iter().flat_map(|(_, g)| g).collect();
    let find = |id: &str| {
        all.iter()
            .find(|c| c["id"] == id)
            .unwrap_or_else(|| panic!("{id}"))
            .clone()
    };
    let is_decomposed = |s: &str| {
        s.chars().any(|c| {
            ('\u{0300}'..='\u{036f}').contains(&c) || ('\u{1100}'..='\u{11ff}').contains(&c)
        })
    };

    for (id, provider) in [
        ("tvp-030", "series"),
        ("tvp-031", "series"),
        ("mov-038", "series"),
    ] {
        let c = find(id);
        assert!(
            is_decomposed(c["input"]["fileName"].as_str().unwrap())
                || is_decomposed(c["input"]["relPath"].as_str().unwrap_or("")),
            "{id} must be an NFD fixture"
        );

        // Act
        let (out, _, _) = r.run(provider, &c["input"]);

        // Assert — 출력 key·제목은 합성형(NFC)이고 기대값과 같다
        assert!(!out.is_null(), "{id}");
        assert_eq!(
            out["path"][0]["key"], c["expected"][provider]["path"][0]["key"],
            "{id}"
        );
        for n in out["path"].as_array().unwrap() {
            assert!(
                !is_decomposed(n["key"].as_str().unwrap()),
                "{id}: key must be NFC"
            );
            assert!(
                !is_decomposed(n["title"].as_str().unwrap()),
                "{id}: title must be NFC"
            );
        }
    }
}

#[test]
fn t_pseries_04_siblings_errors_degrade_without_failing_the_call() {
    // Arrange — 코퍼스의 `siblingsError` 사례 (permission_denied·not_found·unknown_method) + 잘린 목록
    let r = Runner::new(main_js(), 2000);
    let snaps = snapshots();
    let mut seen = 0;

    // Act / Assert — 호출은 성공하고(throw 없음) 스냅샷과 같다
    for (_file, group) in corpus() {
        for c in group {
            let i = &c["input"];
            if i.get("siblingsError").is_some() || i["truncated"] == true {
                seen += 1;
                let id = c["id"].as_str().unwrap();
                for p in PROVIDERS {
                    let (out, calls, _) = r.run(p, i);
                    assert_eq!(out, snaps[id][p], "{id}/{p}");
                    assert!(calls <= HOST_CALL_BUDGET);
                }
            }
        }
    }
    assert!(
        seen >= 5,
        "the corpus must keep the error/truncated cases ({seen})"
    );
}

/// 호출 시간 — 최악 경로: 형제 200개(TV 패턴)·일반 이름 영화(`movie.mkv` + 영화 모음 형제)·형제 400개(검사 상한 초과)
#[test]
fn t_pseries_05_worst_case_provider_calls_stay_far_below_the_two_second_cpu_limit() {
    // Arrange — 기본 한도(cpu 2,000 ms/호출) 그대로. 호스트 대역은 즉시 응답하므로 시간은 워커 실행 + 파이프 왕복이다
    let r = Runner::new(main_js(), 2000);
    let sib = |n: usize, f: &dyn Fn(usize) -> String, size: i64| -> Vec<Value> {
        (0..n)
            .map(|i| json!({ "fileName": f(i), "sizeBytes": size, "mediaType": "video" }))
            .collect()
    };
    let tv200 = sib(
        200,
        &|i| {
            format!(
                "Long.Show.S02E{:03}.1080p.WEB-DL.DDP5.1.H.264-GRP.mkv",
                i + 1
            )
        },
        700_000_000,
    );
    let movies200 = sib(
        200,
        &|i| format!("Movie Number {i} ({}).mkv", 1950 + i % 70),
        1_800_000_000,
    );
    let movies400 = sib(
        400,
        &|i| format!("Random Title {i} 1080p x265 {i}.mkv"),
        900_000_000,
    );
    let scenarios: Vec<(&str, Value)> = vec![
        (
            "tv-200-siblings",
            json!({
            "fileName": "Long.Show.S02E100.1080p.WEB-DL.DDP5.1.H.264-GRP.mkv",
            "relPath": "Long Show/Season 02/Long.Show.S02E100.1080p.WEB-DL.DDP5.1.H.264-GRP.mkv",
            "sizeBytes": 700_000_000, "siblings": tv200 }),
        ),
        (
            "movie-generic-name-200-siblings",
            json!({
            "fileName": "movie.mkv", "relPath": "Mixed Bag/movie.mkv",
            "sizeBytes": 1_800_000_000, "siblings": movies200 }),
        ),
        (
            "movie-400-siblings-over-scan-cap",
            json!({
            "fileName": "video.mkv", "relPath": "Dump/video.mkv",
            "sizeBytes": 900_000_000, "siblings": movies400 }),
        ),
    ];

    // Act — 호출마다 워커 프로세스의 CPU 시간 증가분을 잰다(벽시계는 정보용). 첫 호출은 워커 시작·모듈 로드라 예열로 뺀다
    let _ = r.run("series", &json!({ "fileName": "warm.up.S01E01.mkv", "relPath": "w/warm.up.S01E01.mkv", "sizeBytes": 1 }));
    let mut report = Vec::new();
    let mut worst_cpu = Duration::ZERO;
    for (name, input) in &scenarios {
        for p in PROVIDERS {
            let mut runs: Vec<(Duration, Duration)> =
                (0..15).map(|_| r.run_cpu(p, input)).collect();
            let cpu_max = runs.iter().map(|x| x.0).max().unwrap();
            worst_cpu = worst_cpu.max(cpu_max);
            runs.sort_by_key(|x| x.1);
            let (p50, max) = (runs[runs.len() / 2].1, runs.last().unwrap().1);
            report.push(format!(
                "{name}/{p}: cpu_max={:.1}ms wall p50={:.1}ms max={:.1}ms",
                cpu_max.as_secs_f64() * 1e3,
                p50.as_secs_f64() * 1e3,
                max.as_secs_f64() * 1e3
            ));
        }
    }
    // 코퍼스 전체의 호출당 시간 분포 (194 사례 × 2)
    let all: Vec<(Duration, Duration)> = corpus()
        .into_iter()
        .flat_map(|(_, g)| g)
        .flat_map(|c| PROVIDERS.map(|p| r.run_cpu(p, &c["input"])))
        .collect();
    let corpus_cpu_max = all.iter().map(|x| x.0).max().unwrap();
    worst_cpu = worst_cpu.max(corpus_cpu_max);
    let mut wall: Vec<Duration> = all.iter().map(|x| x.1).collect();
    wall.sort();
    let pct = |q: f64| wall[((wall.len() - 1) as f64 * q) as usize].as_secs_f64() * 1e3;
    report.push(format!(
        "corpus {} calls: cpu_max={:.1}ms wall p50={:.1}ms p95={:.1}ms p99={:.1}ms max={:.1}ms",
        all.len(),
        corpus_cpu_max.as_secs_f64() * 1e3,
        pct(0.5),
        pct(0.95),
        pct(0.99),
        pct(1.0)
    ));
    eprintln!(
        "[T-pseries-05] per provider call (warm worker, instant host stub; wall = informational only)\n  {}",
        report.join("\n  ")
    );

    // Assert — 호출당 워커 CPU 시간이 한도(2 s)의 절반 안. 벽시계는 다른 프로세스와의 경합으로 늘어나므로 단언하지 않는다.
    // (CPU 한도 초과면 호출이 실패해 `run` 이 이미 panic 한다)
    assert!(
        worst_cpu < Duration::from_millis(1000),
        "worst call cpu {worst_cpu:?}"
    );
}

// --- 설정 파일 (series-mapper 1.0.2, T-psettings-50 ~ 54) — 실제 QuickJS 워커 + `settings.get` 대역 ---

fn tv_input(name: &str, rel: &str) -> Value {
    json!({ "fileName": name, "relPath": rel, "sizeBytes": 500_000_000 })
}

fn series_of(out: &Value) -> (String, String) {
    (
        out["path"][0]["key"]
            .as_str()
            .unwrap_or("<null>")
            .to_owned(),
        out["path"][0]["title"]
            .as_str()
            .unwrap_or("<null>")
            .to_owned(),
    )
}

#[test]
fn t_psettings_50_user_aliases_merge_titles_and_win_over_the_builtin_table() {
    // Arrange
    let r = Runner::new(main_js(), 2000);
    let bb = tv_input(
        "Breaking.Bad.S01E01.mkv",
        "Breaking Bad/Season 01/Breaking.Bad.S01E01.mkv",
    );
    let fb1 = tv_input("Foo.Bar.S01E01.mkv", "Foo Bar/Season 01/Foo.Bar.S01E01.mkv");
    let fb2 = tv_input("foo bar S01E02.mkv", "Other/foo bar S01E02.mkv");
    let movie = json!({ "fileName": "Foo Bar (2020).mkv", "relPath": "Movies/Foo Bar (2020).mkv", "sizeBytes": 1_500_000_000 });
    let (_, _, _) = r.run("series", &bb); // 워커 예열(설정 없음 = 기본 표)
    assert_eq!(series_of(&r.run("series", &bb).0).0, "브레이킹배드");

    // Act — 별칭 2개: 새 통합 + 기본 표 덮어쓰기
    r.set_settings(Some((
        json!({ "aliases": { "Foo Bar": "Merged Show", "breaking bad": "BB Remix" } }),
        "r1",
    )));
    let got = (
        series_of(&r.run("series", &fb1).0),
        series_of(&r.run("series", &fb2).0),
        series_of(&r.run("series", &bb).0),
        series_of(&r.run("series", &movie).0),
    );

    // Assert — 두 표기가 한 시리즈로 모이고, 같은 변형이면 사용자 값이 기본 표를 이긴다. 영화 제목에도 적용된다
    let merged = ("mergedshow".to_owned(), "Merged Show".to_owned());
    assert_eq!(got.0, merged);
    assert_eq!(got.1, merged);
    assert_eq!(got.2, ("bbremix".to_owned(), "BB Remix".to_owned()));
    assert_eq!(got.3, merged);

    // 설정을 비우면(새 revision) 기본 동작으로 돌아간다
    r.set_settings(Some((json!({}), DEFAULT_REVISION)));
    assert_eq!(series_of(&r.run("series", &bb).0).0, "브레이킹배드");
    assert_eq!(series_of(&r.run("series", &fb1).0).0, "foobar");
}

#[test]
fn t_psettings_51_wrong_shapes_and_over_limit_items_are_ignored() {
    // Arrange — 효과가 보이는 입력: 65자 잡음 낱말·201번째 잡음·1001번째 별칭·값이 문자열이 아닌 별칭
    let r = Runner::new(main_js(), 2000);
    let long = "x".repeat(65);
    let long_title = tv_input(&format!("Show {long} S01E01.mkv"), "Show/Season 01/x.mkv");
    let noise_199 = tv_input("Show n199 S01E01.mkv", "Show/Season 01/x.mkv");
    let noise_200 = tv_input("Show n200 S01E01.mkv", "Show/Season 01/x.mkv");
    let qux = tv_input("Qux.S01E01.mkv", "Qux/Season 01/Qux.S01E01.mkv");
    let alias_999 = tv_input("variant 0999.S01E01.mkv", "v/variant 0999.S01E01.mkv");
    let alias_1000 = tv_input("variant 1000.S01E01.mkv", "v/variant 1000.S01E01.mkv");
    let inputs = [
        &long_title,
        &noise_199,
        &noise_200,
        &qux,
        &alias_999,
        &alias_1000,
    ];
    let default_out: Vec<Value> = inputs.iter().map(|i| r.run("series", i).0).collect();

    // Act 1 — 최상위 형식 불일치(호스트가 막지 못한 경우)와 잘못된 항목
    r.set_settings(Some((
        json!({
            "aliases": { "qux": 5, "": "E", "   ": "E", "y": "  " },
            "extraNoise": [1, null, {}, long, "has space", "", "  "],
            "extraGenericFolders": [true, "y".repeat(65)],
        }),
        "bad1",
    )));
    let bad_items: Vec<Value> = inputs.iter().map(|i| r.run("series", i).0).collect();
    r.set_settings(Some((
        json!({ "aliases": ["a"], "extraNoise": "x", "extraGenericFolders": 5 }),
        "bad2",
    )));
    let bad_shapes: Vec<Value> = inputs.iter().map(|i| r.run("series", i).0).collect();

    // Assert 1 — 아무것도 바뀌지 않는다(throw 도 없다)
    assert_eq!(bad_items, default_out);
    assert_eq!(bad_shapes, default_out);

    // Act 2 — 한도: 별칭 1,000개까지·잡음 200개까지만 반영
    let aliases: serde_json::Map<String, Value> = (0..=1000)
        .map(|i| (format!("variant {i:04}"), json!("Aliased")))
        .collect();
    let noise: Vec<String> = (0..=200).map(|i| format!("n{i:03}")).collect();
    r.set_settings(Some((
        json!({ "aliases": aliases, "extraNoise": noise }),
        "limits",
    )));

    // Assert 2 — 마지막(1001번째·201번째) 항목은 무시, 그 앞은 적용
    assert_eq!(series_of(&r.run("series", &alias_999).0).1, "Aliased");
    assert_eq!(series_of(&r.run("series", &alias_1000).0).1, "variant 1000");
    assert_eq!(series_of(&r.run("series", &noise_199).0).1, "Show");
    assert_eq!(series_of(&r.run("series", &noise_200).0).1, "Show n200");
}

#[test]
fn t_psettings_52_extra_noise_and_extra_generic_folders_change_titles() {
    // Arrange
    let r = Runner::new(main_js(), 2000);
    let noisy = tv_input(
        "Show GRPX.S01E01.mkv",
        "Show/Season 01/Show GRPX.S01E01.mkv",
    );
    let movie = json!({ "fileName": "Starfall GRPX 2020.mkv", "relPath": "m/Starfall GRPX 2020.mkv", "sizeBytes": 1_500_000_000 });
    let generic = tv_input("03.mkv", "Alpha Show/내 영상/Season 01/03.mkv");
    let before = (
        series_of(&r.run("series", &noisy).0).1,
        series_of(&r.run("series", &movie).0).1,
        series_of(&r.run("series", &generic).0).1,
    );

    // Act
    r.set_settings(Some((
        json!({ "extraNoise": ["grpx"], "extraGenericFolders": ["내 영상"] }),
        "r1",
    )));
    let after = (
        series_of(&r.run("series", &noisy).0).1,
        series_of(&r.run("series", &movie).0).1,
        series_of(&r.run("series", &generic).0).1,
    );

    // Assert — 잡음은 제목에서 빠지고(영화는 그 앞까지), 일반 폴더는 건너뛰어 상위 폴더가 제목이 된다
    assert_eq!(
        before,
        (
            "Show GRPX".to_owned(),
            "Starfall GRPX".to_owned(),
            "내 영상".to_owned()
        )
    );
    assert_eq!(
        after,
        (
            "Show".to_owned(),
            "Starfall".to_owned(),
            "Alpha Show".to_owned()
        )
    );
}

/// 번호 + 제목 형제 `n` 개를 가진 폴더에서 `idx` 번째 파일을 부른 입력 (잘림 여부 지정)
fn numbered_input(folder: &str, n: usize, idx: usize, truncated: bool) -> Value {
    let names: Vec<String> = (1..=n)
        .map(|i| format!("{i:02}.강의 제목 {i}.mp4"))
        .collect();
    let siblings: Vec<Value> = names
        .iter()
        .map(|f| json!({ "fileName": f, "sizeBytes": 500_000_000, "mediaType": "video" }))
        .collect();
    json!({ "fileName": names[idx], "relPath": format!("{folder}/{}", names[idx]), "sizeBytes": 500_000_000,
            "siblings": siblings, "truncated": truncated })
}

#[test]
fn t_pseries_06_numbered_folder_rule_r1_applies_only_to_non_generic_folders_with_three_or_more_untruncated_siblings()
 {
    // Arrange — 분류: Happy / Boundary(2·3개) / Business rule(일반 폴더·사용자 일반 폴더·잘림)
    let r = Runner::new(main_js(), 2000);
    let hit = |v: Value| r.run("series", &v).0;

    // Act / Assert — 3개 이상이면 폴더 이름 시리즈의 회차(E02, 신뢰도 0.7)
    let ok = hit(numbered_input("한국/좋은 강의", 3, 1, false));
    assert_eq!(
        series_of(&ok),
        ("좋은강의".to_owned(), "좋은 강의".to_owned())
    );
    assert_eq!(
        (ok["sort"].as_i64(), ok["label"].as_str()),
        (Some(2), Some("E02 — 강의 제목 2"))
    );
    assert!((ok["confidence"].as_f64().unwrap() - 0.7).abs() < 1e-9);
    // 경계: 2개 → 영화 노드(파일 제목), 일반 폴더 `movie`·`영화` → 시리즈 아님, 잘린 형제 목록 → 시리즈 아님
    for out in [
        hit(numbered_input("한국/좋은 강의", 2, 0, false)),
        hit(numbered_input("movie", 5, 0, false)),
        hit(numbered_input("한국/영화", 5, 2, false)),
        hit(numbered_input("한국/좋은 강의", 5, 0, true)),
    ] {
        assert_ne!(series_of(&out).1, "좋은 강의", "{out}");
        assert!(out["path"].as_array().is_none_or(|p| p.len() == 1), "{out}");
    }
    // 사용자 일반 폴더(설정)도 막는다
    r.set_settings(Some((
        json!({ "extraGenericFolders": ["좋은 강의"] }),
        "r1",
    )));
    let blocked = hit(numbered_input("한국/좋은 강의", 5, 0, false));
    assert_ne!(series_of(&blocked).1, "좋은 강의");
}

#[test]
fn t_psettings_53_tables_are_rebuilt_only_when_the_revision_changes() {
    // Arrange
    let r = Runner::new(main_js(), 2000);
    let fb = tv_input("Foo.Bar.S01E01.mkv", "Foo Bar/Season 01/Foo.Bar.S01E01.mkv");
    r.set_settings(Some((json!({ "aliases": { "foo bar": "First" } }), "m1")));
    assert_eq!(series_of(&r.run("series", &fb).0).1, "First");

    // Act 1 — 값만 바뀌고 revision 이 같으면(호스트 계약상 일어나지 않음) 다시 만들지 않는다
    r.set_settings(Some((json!({ "aliases": { "foo bar": "Second" } }), "m1")));
    let same_rev = series_of(&r.run("series", &fb).0).1;
    // Act 2 — revision 이 바뀌면 반영
    r.set_settings(Some((json!({ "aliases": { "foo bar": "Second" } }), "m2")));
    let new_rev = series_of(&r.run("series", &fb).0).1;

    // Assert
    assert_eq!(same_rev, "First");
    assert_eq!(new_rev, "Second");
}

#[test]
fn t_psettings_54_a_failing_settings_get_means_empty_settings_and_the_call_still_succeeds() {
    // Arrange — 구 호스트(`unknown_method`), revision 이 빈 응답
    let r = Runner::new(main_js(), 2000);
    let snaps = snapshots();
    let c = corpus()
        .into_iter()
        .flat_map(|(_, g)| g)
        .find(|c| c["id"] == "tvp-030")
        .unwrap();
    let id = c["id"].as_str().unwrap();

    for settings in [
        None,
        Some((json!({ "aliases": { "breaking bad": "Ignored" } }), "")),
    ] {
        // Act
        r.set_settings(settings);
        for p in PROVIDERS {
            let (out, calls, _) = r.run(p, &c["input"]);

            // Assert — 스냅샷과 같다(호출은 throw 하지 않는다)
            assert_eq!(out, snaps[id][p], "{id}/{p}");
            assert!(calls <= HOST_CALL_BUDGET);
        }
        // revision 이 빈 응답의 값은 쓰지 않는다 — 기본 별칭 표가 그대로다
        let bb = tv_input(
            "Breaking.Bad.S01E01.mkv",
            "Breaking Bad/Season 01/Breaking.Bad.S01E01.mkv",
        );
        assert_eq!(series_of(&r.run("series", &bb).0).1, "브레이킹 배드");
    }
}

#[test]
fn t_psettings_55_the_cached_revision_is_sent_and_an_unchanged_reply_keeps_the_tables() {
    // Categories: Happy(ifRevision 전송·unchanged) / External(ifRevision 를 모르는 호스트) — 게이트: 설정 값이 실제로 쓰이는 상태
    // Arrange
    let r = Runner::new(main_js(), 2000);
    let fb = tv_input("Foo.Bar.S01E01.mkv", "Foo Bar/Season 01/Foo.Bar.S01E01.mkv");
    r.set_settings(Some((json!({ "aliases": { "foo bar": "First" } }), "m1")));

    // Act: 세 번 — 첫 호출은 `{}`, 이후는 마지막 revision 을 넘긴다
    let outs: Vec<String> = (0..3)
        .map(|_| series_of(&r.run("series", &fb).0).1)
        .collect();

    // Assert: unchanged 응답에도 사용자 표가 유지된다
    assert_eq!(outs, ["First", "First", "First"]);
    assert_eq!(
        r.settings_params(),
        [
            json!({}),
            json!({ "ifRevision": "m1" }),
            json!({ "ifRevision": "m1" })
        ]
    );

    // Act: revision 이 바뀌면 값을 받아 반영한다
    r.set_settings(Some((json!({ "aliases": { "foo bar": "Second" } }), "m2")));
    assert_eq!(series_of(&r.run("series", &fb).0).1, "Second");

    // Arrange/Act: ifRevision 를 거절하는 호스트 — `{}` 로 다시 불러 값을 받는다
    r.reject_if_revision(true);
    r.set_settings(Some((json!({ "aliases": { "foo bar": "Third" } }), "m3")));
    let before = r.settings_params().len();
    let third = series_of(&r.run("series", &fb).0).1;

    // Assert
    assert_eq!(third, "Third");
    assert_eq!(
        r.settings_params()[before..],
        [json!({ "ifRevision": "m2" }), json!({})],
        "fallback to a plain call after bad_request"
    );
}
