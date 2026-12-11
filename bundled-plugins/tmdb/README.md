# tmdb (TMDB 연결)

> This application uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB.
> 이 앱은 TMDB 와 TMDB API 를 사용하지만 TMDB 가 보증·인증·승인한 것이 아닙니다.

시리즈 구성의 **1단 노드(시리즈·영화 제목)를 TMDB 작품에 연결**해 포스터·줄거리·출연 정보를 붙이는 기본 제공 **보강(enrichment) 플러그인**입니다. 이전에는 series-mapper 3.0.0 안에 들어 있던 TMDB 연결을 4.0.0 에서 분리한 것이며(그 전에는 별도 플러그인 tmdb-mapper), 구성 플러그인은 트리만 만들고 이 플러그인이 연결만 합니다.

- 매니페스트: `contributes.providers.enrichment` 의 `tmdb`(`targetShape: "series"`, `source: "tmdb"`), 권한 `meta.tmdb`, 비밀 `tmdbApiKey`, 설정 `settings.json`. **매니페스트가 `shape: "series"` 를 선언한 모든 구성**(series-mapper 가 아니어도)의 1단 노드를 대상으로 합니다. 같은 `(shape, source)` 보강은 한 번에 하나만 켤 수 있습니다.
- **입력은 노드 하나뿐입니다**: `node.key`·`node.title`·`node.attrs`. 자산·경로·파일 이름·연도·폴더를 볼 수 없고 `asset.*` 는 쓸 수 없습니다. `meta.search` 는 **`assetId` 없이**(노드 범위) 부르며 호스트 **캐시만** 읽습니다.
- **켜는 조건**: 설정 > 플러그인 > TMDB 카드의 TMDB 영역에서 **TMDB 전송에 동의**하고, TMDB API 키를 설정 파일에 넣어야 합니다. 호스트는 동의가 허용되고 플러그인이 켜져 있을 때만 이 provider 를 부르므로 `meta.status` 를 부르지 않습니다. `meta.tmdb` 권한은 권한 Dialog 가 아니라 이 동의로만 허용됩니다.
- **반환값**: 캐시에 아직 없으면(`unavailable`) 오류 없이 `{}`(판단 보류 — 이전 연결 유지, 앱이 뒤에서 받아 둔 뒤 다시 호출) · 후보가 없거나 점수가 낮거나 제외된 제목이면 `{ link: null }`("연결 없음") · 연결이면 `{ link: { source: "tmdb", type: "tv" | "movie", id, review? } }`. 사용자가 고정한 연결은 어느 경우에도 바뀌지 않습니다.

## 판단 방식

1. **제목 제외**: 내장 코드형 패턴(품번 `ABP-123`, FC2·1pon·carib·heyzo 등)과 설정 `excludeTitlePatterns` 에 맞는 제목은 조회하지 않고 `{ link: null }` 입니다(검색 0회).
2. **ID 태그**: 구성 플러그인이 이름 속 `[tmdbid-1399]` 를 노드 key `tmdb:1399` 로 만들어 줍니다(series-mapper 의 `idTag`, 회차 경로에만 — 영화는 key 가 제목). 이 플러그인은 key 가 `tmdb:<숫자>` 이면 검색 없이 TV 1399 로 직접 연결합니다(영화 ID 는 검색으로 넘어갑니다). `imdb`·`tvdb` 태그 key 는 검색합니다. 제목 제외가 ID 태그보다 먼저입니다.
3. **검색**: 1단 노드마다 TMDB 전체 검색(`multi`) **한 번**으로 후보를 받아(TV·영화·인물 중 TV·영화만 사용) 점수를 매깁니다. TV/영화를 미리 가르지 않고, 고른 후보의 종류(`tv`/`movie`)가 연결에 기록됩니다.
   - 점수 = 질의와 후보 제목(번역 제목·원제)의 유사도(정규화 후 같으면 1.0, 아니면 문자 bigram Dice, 질의가 후보 제목에 포함되면 0.7~0.8). 0.9 미만이고 조회 언어가 en-US 가 아니면 en-US 로 한 번 더 비교합니다.
   - `minConfidence`(기본 0.9) 이상이면 자동 연결, 0.7 이상은 **"확인 필요"**(`review: true`, 설정 > 연결 변경에서 사용자가 확정), 그 아래는 연결 없음. 0.6 미만은 설정과 무관하게 연결하지 않습니다.
   - **동명 작품**: 0.9 이상 후보가 둘 이상이면(TV·영화를 합쳐서 셈) 투표 수가 가장 많은 후보를 고르되 항상 "확인 필요"입니다. 최고 점수 후보와 현지화 제목(정규화 후 정확히 같은 것만)이 같은 후보가 있으면 원제가 달라 점수가 낮아도 동명으로 봅니다.
   - 제목 앞뒤의 편성 표기(`월화드라마`, `일밤 2부`, `… 특집`)와 제목 속 시즌 번호(`시즌 2`, `2기`)는 떼고 검색합니다. `비하인드`·`스페셜`·`에필로그`·`특별판`·`SP`·`하드털이`·`making cut` 로 끝나는 노드는 부모 작품으로 검색하되 항상 "확인 필요"입니다.
4. **시즌 정보**: 연결이 TV 이고 설정 `episodeTitles` 가 켜져 있으면 시즌(회차 목록) 조회를 호스트에 맡기고, 꺼져 있거나 연결이 영화면 `seasons: false` 를 돌려 시즌 조회를 만들지 않습니다(3.0.0 도 영화 연결에는 시즌·회차 정보를 붙이지 않았습니다). 시즌·회차 **번호**는 구성 플러그인의 `attrs` 가 주며 이 플러그인과 무관하게 저장됩니다.

연결은 **노드 입력(key·제목)과 호스트 캐시만으로** 정해지며 파일 연도·회차 유무·폴더 같은 자산별 신호는 쓰지 않습니다(3.0.0 도 같은 규칙이었습니다). 그 대가로 동명 TV·영화의 "확인 필요"가 늘어납니다. **노드 key·제목은 구성 플러그인이 정한 값이며 TMDB 에서 받은 제목은 노드에 넣지 않습니다.**

### 보내는 것과 보내지 않는 것

| 구분 | 내용 |
|---|---|
| **TMDB 로 가는 것** | 검색 질의(정규화한 **시리즈·영화 제목**, **단독 영화 제목 포함**)와 언어, 연결된 작품의 id(상세·시즌 조회), 포스터 이미지 요청 |
| **가지 않는 것** | 파일 경로·파일 이름·자산 id·**연도**(검색에 연도를 쓰지 않음)·파일 내용·썸네일. 원본 미디어는 읽지도 보내지도 않습니다 |
| **제외되는 제목** | 내장 코드형 패턴(품번 `ABP-123`, FC2·1pon·carib·heyzo 등)과 설정의 `excludeTitlePatterns` 에 맞는 제목은 조회하지 않고 "연결 없음"으로 둡니다 |

- 전송 범위는 **라이브러리 그룹에 넣은 관리 폴더의 항목만**입니다. 그룹 어디에도 표시되지 않는 폴더의 항목은 조회하지 않습니다. 모든 폴더를 한 그룹에 넣으면 이 제한은 효과가 없습니다.
- 개인 영상(촬영본 등)이 있는 폴더는 그룹에 넣지 마세요. 폴더 단위 제외(`excludeFolders`)는 4.0.0 에서 없어졌습니다 — 이 플러그인은 자산·폴더를 볼 수 없기 때문입니다. 제목으로 거를 수 있다면 `excludeTitlePatterns` 를 쓰세요. 제외 패턴에 걸리지 않은 제목은 전송됩니다.
- **API 키는 설정 파일(`MAMData\plugin-data\app.velio.tmdb\settings.json`)에 평문으로 저장됩니다.** 플러그인 스크립트와 로그에는 전달되지 않지만 파일을 읽을 수 있는 사람은 볼 수 있습니다. 설정 파일은 DB 백업에 **포함되지 않으므로** PC 를 바꾸면 키를 다시 넣어야 합니다.
- TMDB 데이터(제목·줄거리·포스터)는 AI 분석 입력·임베딩에 쓰지 않습니다(TMDB 약관).

## 설정 키 (`settings.json`)

설정 > 플러그인 > TMDB 카드의 **[설정 열기]** 로 사용자 파일이 만들어지고 열립니다. 주석(`//`, `/* */`)과 끝 쉼표를 쓸 수 있습니다.

| 키 | 형식 | 기본 | 역할 |
|---|---|---|---|
| `tmdbApiKey` | 문자열 | `""` | TMDB API 키(32자) 또는 읽기 토큰. **평문 저장**, 스크립트에 전달되지 않음 |
| `language` | `"ko-KR"` `"en-US"` `"ja-JP"` `"de-DE"` `"es-ES"` `"fr-FR"` | `""`(앱 언어) | 조회 언어. 목록에 없는 값은 앱 언어 |
| `minConfidence` | 0.0 ~ 1.0 | 0.9 | 자동 연결 기준. 0.6 미만은 설정과 무관하게 연결하지 않음 |
| `excludeTitlePatterns` | 정규식 문자열 목록(최대 50개·각 200자) | `[]` | 보내지 않을 제목. 잘못된 정규식은 무시 |
| `episodeTitles` | `true`/`false` | `true` | 시즌·회차 정보 사용(`false` 면 `seasons: false`) |

형식이 맞지 않는 항목은 항목별로 기본값을 씁니다. 저장해도 이미 처리한 노드에는 반영되지 않으니 설정에서 **전체 다시 실행**을 하세요. 3.0.0 의 `excludeFolders` 키는 이 플러그인에 없습니다(앱이 이전 설정을 옮길 때도 제외됩니다).

## 알려진 한계

- 단독 영화의 동명 작품 정밀도는 측정된 적이 없습니다. 연도를 쓰지 않으므로 동명 영화는 "확인 필요"로 가며, 연결 변경 Dialog 에서 확정해야 합니다.
- 노드 제목 표기가 다른 자산(`Spider-Man` / `Spider Man`)이 같은 key 로 합쳐지면, 노드 제목은 마지막으로 기록된 표기가 되므로 질의가 달라 연결이 어긋날 수 있습니다.
- 점수는 제목 유사도뿐이라 비슷한 이름의 다른 작품이 0.9 이상으로 보일 수 있습니다 — 자동 연결 결과도 연결 변경 Dialog 로 바꿀 수 있습니다.
- 폴더 단위 제외가 없습니다(위 참고). 시즌 번호가 필요한 정보는 구성 플러그인의 `attrs` 에 의존합니다.
- 개발 하네스(`scripts/tmdb-plugin-accuracy.mjs`)의 수치는 **합성 응답** 기준 회귀 지표이며 실제 TMDB 정확도가 아닙니다. 실호출은 하지 않습니다. 권위 있는 실행은 실제 QuickJS 워커를 쓰는 Rust 시험입니다.

## 수정해서 쓰기

1. 설정 > 플러그인에서 `tmdb` 카드의 `⋯` > **편집용 복사본 만들기…** 로 원하는 폴더에 소스를 복사합니다(관리 폴더·MAMData 안은 거부됩니다).
2. 복사본의 `main.js` 맨 위 `TMDB_RULES`(점수 구간·코드형 제목·편성 접두/접미·시즌 꼬리)만 고칩니다.
3. **폴더에서 설치** 로 같은 id(`app.velio.tmdb`)를 설치하면 출처가 "사용자 설치"로 바뀌어 앱 업데이트가 자동으로 바꾸지 않습니다. 다른 id 로 설치해 같은 `(series, tmdb)` 보강을 두 개 켜면 켜기가 거부됩니다(하나만 켤 수 있음).
4. 타입 점검: 복사본 폴더에서 `tsc --ignoreConfig --noEmit --allowJs --checkJs main.js` (같은 폴더의 `plugin-api.d.ts` 를 참조).

## 변경 내역

- **1.0.1**: 설정 템플릿에 호스트 예약 키 `order`(기본 200)를 추가했습니다. 매칭 코드는 1.0.0 과 같습니다.
- **1.0.0**: series-mapper 3.0.0 의 TMDB 연결 코드(질의 정규화·편성 접두/시즌 꼬리 제거·점수·en-US 2차 조회·동명 규칙·부가 영상 접미 "확인 필요"·`[tmdbid-N]` 직접 연결·코드형/사용자 제외 패턴·`minConfidence`·`language`)를 노드 단위 보강 provider 로 옮겼습니다. 입력은 노드뿐이고 `meta.search` 를 `assetId` 없이 부릅니다. `excludeFolders` 는 없앴고, `seasons: false` 가 `episodeTitles` 설정(과 영화 연결)을 나타냅니다. 3.0.0 의 설정·동의·캐시는 앱이 이관 단계에서 옮깁니다.

---

## English summary

`tmdb` is a bundled **enrichment** plugin: it links the depth-1 nodes (series and movie titles) of any structure provider declaring `shape: "series"` to TMDB works. It was split out of series-mapper 3.0.0 (which had absorbed tmdb-mapper). It sees ONLY the node (`key`, `title`, `attrs`) — no assets, paths, file names, years or folders — and calls `meta.search` without `assetId` (node scope, host cache only). Returns `{}` on a cache miss (host retries after the cache fills), `{ link: null }` for "no link", `{ link: { source: 'tmdb', type, id, review? } }` for a match; `seasons: false` when `episodeTitles` is off or the link is a movie. A `tmdb:<N>` node key (built by the structure plugin from a `[tmdbid-N]` tag) links directly to TV N. Works only after you consent to TMDB in Settings > Plugins and provide an API key (stored in plain text in `MAMData\plugin-data\app.velio.tmdb\settings.json`, not in the DB backup). Only the normalised title and language are sent (never file paths, names or years); keys: `tmdbApiKey`, `language`, `minConfidence`, `excludeTitlePatterns`, `episodeTitles`. `excludeFolders` no longer exists. TMDB data is never used for AI analysis or embeddings.

This application uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB.
