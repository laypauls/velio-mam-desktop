//! TMDB 제품 HTTP 시험 (T-tmdb-http-01~06, T-tmdb-imghttp-01~02) — **실제 TMDB 호출 없음**: 127.0.0.1 로컬 소켓 서버만 쓴다.
//! 분류: Validation(URL 조립·인코딩·호스트 규칙) / External(3xx·401·429·오프라인·타임아웃) / Boundary(본문 상한 ±1) / Business rule(인증 위치·리다이렉트 미추종)

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mam_core::plugin_files::images::{AllowedUrl, FetchError, ImageFetcher};
use mam_core::tmdb::http::{MAX_BODY, PATH_SEARCH_MULTI, PATH_SEASON};
use mam_core::tmdb::{Auth, TmdbHttp, TmdbRequest, TransportError};

use super::*;

const V3: &str = "0123456789abcdef0123456789abcdef";
const BEARER: &str = "aaaa.bbbb.cccc";

fn auth(raw: &str) -> Auth {
    Auth::parse(raw).unwrap()
}

fn req<'a>(
    auth: &'a Auth,
    path: &'static str,
    args: &[&str],
    query: &[(&'static str, &str)],
) -> TmdbRequest<'a> {
    TmdbRequest {
        path,
        path_args: args.iter().map(|s| (*s).to_owned()).collect(),
        query: query.iter().map(|(k, v)| (*k, (*v).to_owned())).collect(),
        auth,
        timeout: Duration::from_secs(5),
    }
}

/// 응답을 차례로 하나씩 내보내는 로컬 서버 — 받은 요청 머리를 기록한다. 연결마다 한 응답 후 닫는다
fn serve(responses: Vec<Vec<u8>>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    std::thread::spawn(move || {
        for resp in responses {
            let Ok((mut s, _)) = listener.accept() else {
                return;
            };
            let mut head = Vec::new();
            let mut buf = [0u8; 1024];
            while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => head.extend_from_slice(&buf[..n]),
                }
            }
            log.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&head).into_owned());
            let _ = s.write_all(&resp);
            let _ = s.flush();
        }
    });
    (origin, seen)
}

fn http(status: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str("\r\n");
    let mut bytes = out.into_bytes();
    bytes.extend_from_slice(body);
    bytes
}

#[test]
fn t_tmdb_http_01_url_is_assembled_from_the_template_with_encoded_query_and_v3_key_last() {
    // Arrange
    let v3 = auth(V3);
    let bearer = auth(BEARER);
    let q = [("query", "숲 & 나무=1/2"), ("language", "ko-KR")];

    // Act
    let with_key = build_url(API_ORIGIN, &req(&v3, PATH_SEARCH_MULTI, &[], &q));
    let no_key = build_url(
        API_ORIGIN,
        &req(
            &bearer,
            PATH_SEASON,
            &["1399", "2"],
            &[("language", "en-US")],
        ),
    );

    // Assert: 템플릿 조립·퍼센트 인코딩·api_key 는 마지막(V3 만), Bearer 는 URL 에 키가 없다
    assert_eq!(
        with_key,
        format!(
            "https://api.themoviedb.org/3/search/multi?query=%EC%88%B2%20%26%20%EB%82%98%EB%AC%B4%3D1%2F2&language=ko-KR&api_key={V3}"
        )
    );
    assert_eq!(
        no_key,
        "https://api.themoviedb.org/3/tv/1399/season/2?language=en-US"
    );
    assert!(!no_key.contains(BEARER) && !no_key.contains("api_key"));
}

#[test]
fn t_tmdb_http_02_v3_key_travels_in_the_query_and_bearer_in_the_header_never_both() {
    // Arrange
    let body = br#"{"ok":true}"#;
    let (origin, seen) = serve(vec![
        http("200 OK", &[("Content-Type", "application/json")], body),
        http("200 OK", &[], body),
    ]);
    let client = UreqTmdbHttp::for_test(&origin);
    let (v3, bearer) = (auth(V3), auth(BEARER));

    // Act
    let a = client
        .get(&req(&v3, PATH_SEARCH_MULTI, &[], &[("query", "x")]))
        .unwrap();
    let b = client
        .get(&req(&bearer, PATH_SEARCH_MULTI, &[], &[("query", "x")]))
        .unwrap();

    // Assert
    assert_eq!((a.status, a.body.as_slice()), (200, &body[..]));
    assert_eq!(b.status, 200);
    let seen = seen.lock().unwrap().clone();
    let (first, second) = (seen[0].to_lowercase(), seen[1].to_lowercase());
    assert!(
        first.starts_with("get /3/search/multi?query=x&api_key="),
        "{first}"
    );
    assert!(!first.contains("authorization:"), "{first}");
    assert!(
        second.starts_with("get /3/search/multi?query=x "),
        "{second}"
    );
    assert!(
        second.contains(&format!("authorization: bearer {BEARER}")),
        "{second}"
    );
    assert!(!second.contains("api_key") && !first.contains("cookie:"));
}

#[test]
fn t_tmdb_http_03_a_redirect_is_returned_as_is_and_never_followed() {
    // Arrange: 첫 응답이 302 — 따라간다면 두 번째 연결이 생긴다
    let (origin, seen) = serve(vec![
        http(
            "302 Found",
            &[("Location", "http://127.0.0.1:9/elsewhere")],
            b"moved",
        ),
        http("200 OK", &[], b"{}"),
    ]);
    let client = UreqTmdbHttp::for_test(&origin);
    let v3 = auth(V3);

    // Act
    let r = client.get(&req(&v3, PATH_SEARCH_MULTI, &[], &[])).unwrap();

    // Assert
    assert_eq!(r.status, 302);
    assert!(r.body.is_empty(), "3xx 본문은 읽지 않는다");
    assert_eq!(
        seen.lock().unwrap().len(),
        1,
        "리다이렉트를 따라가지 않았다"
    );
}

#[test]
fn t_tmdb_http_04_error_statuses_keep_retry_after_and_drop_the_body() {
    // Arrange
    let (origin, _) = serve(vec![
        http(
            "429 Too Many Requests",
            &[("Retry-After", "120")],
            b"{\"status_message\":\"slow down\"}",
        ),
        http(
            "401 Unauthorized",
            &[],
            b"{\"status_message\":\"Invalid API key\"}",
        ),
        http("500 Internal Server Error", &[], b""),
    ]);
    let client = UreqTmdbHttp::for_test(&origin);
    let v3 = auth(V3);

    // Act
    let limited = client.get(&req(&v3, PATH_SEARCH_MULTI, &[], &[])).unwrap();
    let rejected = client.get(&req(&v3, PATH_SEARCH_MULTI, &[], &[])).unwrap();
    let server = client.get(&req(&v3, PATH_SEARCH_MULTI, &[], &[])).unwrap();

    // Assert
    assert_eq!(
        (limited.status, limited.retry_after.as_deref()),
        (429, Some("120"))
    );
    assert!(
        limited.body.is_empty() && rejected.body.is_empty(),
        "오류 본문은 쓰지 않는다"
    );
    assert_eq!((rejected.status, rejected.retry_after), (401, None));
    assert_eq!(server.status, 500);
}

#[test]
fn t_tmdb_http_05_body_limit_accepts_exactly_the_cap_and_rejects_one_more() {
    // Arrange
    let exact = vec![b' '; MAX_BODY];
    let over = vec![b' '; MAX_BODY + 1];
    let (origin, _) = serve(vec![
        http("200 OK", &[], &exact),
        http("200 OK", &[], &over),
    ]);
    let client = UreqTmdbHttp::for_test(&origin);
    let v3 = auth(V3);

    // Act
    let at_cap = client.get(&req(&v3, PATH_SEARCH_MULTI, &[], &[]));
    let beyond = client.get(&req(&v3, PATH_SEARCH_MULTI, &[], &[]));

    // Assert
    assert_eq!(at_cap.unwrap().body.len(), MAX_BODY);
    assert_eq!(beyond.unwrap_err(), TransportError::TooLarge);
}

#[test]
fn t_tmdb_http_06_unreachable_host_is_offline_and_a_silent_server_times_out() {
    // Arrange: 닫힌 포트 / 연결만 받고 응답하지 않는 서버
    let closed = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", l.local_addr().unwrap())
    };
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let silent_origin = format!("http://{}", silent.local_addr().unwrap());
    let keep = std::thread::spawn(move || {
        let held = silent.accept().map(|(s, _)| s);
        std::thread::sleep(Duration::from_millis(600));
        drop(held);
    });
    let v3 = auth(V3);
    let mut quick = req(&v3, PATH_SEARCH_MULTI, &[], &[]);
    quick.timeout = Duration::from_millis(200);

    // Act
    let offline = UreqTmdbHttp::for_test(&closed).get(&req(&v3, PATH_SEARCH_MULTI, &[], &[]));
    let timeout = UreqTmdbHttp::for_test(&silent_origin).get(&quick);

    // Assert
    assert_eq!(offline.unwrap_err(), TransportError::Offline);
    assert_eq!(timeout.unwrap_err(), TransportError::Timeout);
    keep.join().unwrap();
}

#[test]
fn t_tmdb_imghttp_01_fetch_returns_bytes_and_maps_redirect_status_and_size() {
    // Arrange
    let png = vec![1u8, 2, 3, 4, 5];
    let (origin, seen) = serve(vec![
        http("200 OK", &[], &png),
        http(
            "301 Moved Permanently",
            &[("Location", "http://127.0.0.1:9/x")],
            b"",
        ),
        http("404 Not Found", &[], b"nope"),
        http("200 OK", &[], &[0u8; 11]),
    ]);
    let fetcher = UreqImageFetcher::for_test(&origin);
    let url = |p: &str| format!("{origin}/t/p/w342/{p}");
    let t = Duration::from_secs(5);

    // Act / Assert
    assert_eq!(fetcher.fetch(&url("a.jpg"), 100, t), Ok(png));
    assert_eq!(
        fetcher.fetch(&url("b.jpg"), 100, t),
        Err(FetchError::Redirect)
    );
    assert_eq!(
        fetcher.fetch(&url("c.jpg"), 100, t),
        Err(FetchError::Status(404))
    );
    assert_eq!(
        fetcher.fetch(&url("d.jpg"), 10, t),
        Err(FetchError::TooLarge)
    );
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 4, "리다이렉트 때문에 추가 연결이 생기지 않았다");
    let head = seen[0].to_lowercase();
    assert!(head.starts_with("get /t/p/w342/a.jpg "), "{head}");
    assert!(
        !head.contains("authorization:") && !head.contains("cookie:") && !head.contains("api_key")
    );
}

#[test]
fn t_tmdb_imghttp_02_only_the_image_host_is_contacted() {
    // Arrange: 제품 구성 — 호스트 규칙만 시험한다 (규칙에 걸리면 연결하지 않는다)
    let fetcher = UreqImageFetcher::new();
    let other = AllowedUrl::https("example.com", "/t/p/w342/a.jpg").unwrap();
    let api = AllowedUrl::https("api.themoviedb.org", "/3/configuration").unwrap();

    // Act / Assert
    assert_eq!(
        fetcher.get(&other, 1000, Duration::from_secs(1)),
        Err(FetchError::Other)
    );
    assert_eq!(
        fetcher.get(&api, 1000, Duration::from_secs(1)),
        Err(FetchError::Other)
    );
    assert!(IMAGE_HOST_PREFIX.starts_with("https://image.tmdb.org/"));
    assert!(API_ORIGIN.starts_with("https://") && !API_ORIGIN.ends_with('/'));
}
