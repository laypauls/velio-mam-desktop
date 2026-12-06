# series-mapper (시리즈 정리)

파일 이름과 폴더 이름만 보고 동영상을 **시리즈 › 시즌 › 회차**(회차가 있을 때) 또는 **제목 노드**(회차가 없을 때)로 묶어, 라이브러리에 구성 보기(`series` 구성 하나)를 만드는 기본 제공 플러그인입니다. 기본은 꺼져 있고, 설정 > 플러그인에서 권한(메타데이터 읽기, 위치(상대 경로) 읽기)에 동의한 뒤 켭니다.

- 원본 파일을 열지 않고 직접 네트워크를 쓰지 않습니다. 호스트가 주는 `asset.get`(파일 이름·크기·관리 폴더 기준 상대 경로)과 `asset.siblings`(같은 폴더의 파일 목록)로 트리를 만듭니다. TMDB 연결(3.0.0~)은 **선택 기능**이라 동의 전에는 쓰이지 않습니다(아래 "TMDB 연결"). 자산 하나당 호스트 호출은 TMDB 없이 4회(`settings.get`·`asset.get`·`asset.siblings`·`meta.status`; 회차·제목을 정하지 못해 결과가 없는 자산은 `meta.status` 를 부르지 않음)이며, TMDB 가 허용된 때만 `meta.search` 가 최대 2회 더해집니다.
- 결과는 판단 근거별 신뢰도(`confidence`)와 함께 돌려줍니다. 0.6 미만이면 앱이 "확인 필요"로 분류하므로 사용자가 제안을 수락하거나 다른 시리즈로 옮길 수 있습니다.
- 구성 1개: `series`(트리 제목 "시리즈", 최대 2단 — 시리즈 › 시즌). **TV와 영화를 구분하지 않습니다**: 회차 패턴이 있으면 `시리즈 › (시즌)`, 없으면 제목 1단 노드(속편은 같은 노드로 묶임). 같은 제목의 TV와 영화는 한 노드(key = 제목)로 합쳐집니다. 라이브러리 그룹(사용자 정의)을 열면 연결한 관리 폴더의 자산만으로 이 트리를 거릅니다.

## 판단 순서 (요약)

1. 파일 이름·폴더 이름을 NFC로 정규화(macOS·일부 NAS의 분해형 한글도 같은 이름이 됨).
2. 구성 밖(`null`): Extras류 폴더 안, 샘플·예고편·카메라/화면 녹화 이름, 같은 폴더 최대 영상의 5% 이하이면서 200MB 미만인 영상.
3. 회차 패턴이 있으면 `시리즈 › (시즌)` 경로, 제목은 패턴 앞부분(없으면 상위 폴더, 시즌 폴더는 건너뜀). 시즌은 패턴 → 가장 가까운 시즌 폴더 → 없음 순.
4. 회차가 아니고 제목을 정할 수 있으면 제목 1단 노드. key = 연도·속편 표시를 뺀 제목, 정렬 = 속편 번호 → 연도.
   - **R1(번호 + 제목 폴더)**: 회차 패턴이 없어도 같은 폴더에 `01.제목`·`02 제목` 꼴 영상이 서로 다른 번호로 3개 이상이면 시리즈 = 폴더 이름(`최승필_책읽기의.기적` → `최승필 책읽기의 기적`), 회차 = 앞 번호, 라벨 `E01 — 제목`, 신뢰도 0.7(`numberedFolder`). 폴더 이름이 일반 폴더(`movie`·`영화`·`다운로드` 등 + 설정의 `extraGenericFolders`)·시즌 폴더이거나 형제 목록이 잘렸으면 적용하지 않고, 연도가 있는 이름(`12 Angry Men (1957)`)은 세지 않습니다. 번호 매긴 영화 모음이 일반 폴더가 아닌 폴더에 있으면 폴더 이름 시리즈로 묶이는 것이 알려진 절충입니다.
5. key = 소문자 + 문자·숫자(`\p{L}\p{N}`)만 남김. 한글을 지우지 않습니다(라틴 문자만 남기는 방식은 한글 제목을 통째로 지웁니다).

## RULES 항목 (`main.js` 맨 위 — 고치는 곳은 여기뿐)

| 항목 | 역할 | 예 |
|---|---|---|
| `episode` | 회차 패턴. 위에서부터 먼저 맞는 것 하나. 이름 있는 그룹 `season`·`eps`·`date`, `conf`는 `confidence` 키 | `Show.S01E03` · `S01E01E02`(첫 회차로 정렬, 라벨에 범위) · `S00E01`(스페셜) · `1x03` · `Season 1 Episode 3` · `시즌2 03화` · `프로그램.E123.240101`(정렬은 회차, 날짜는 라벨) · `3화`/`제3회` · `E03` · `Show - 03` · `프로그램 240102`(날짜만) · `발리에서 생긴일 01부`·`제3부`(N부 — 날짜 규칙 뒤, `20부작` 처럼 뒤가 한글이면 제외) · `프로그램.060506.e001`(날짜가 회차 앞 — 날짜는 제목에서 빼고 라벨로) · `드라마 1-2회 합본`(범위·합본은 제목에서 뺌, 첫 회차로 정렬) · `dashNumber` 는 이름에 연도가 있으면 건너뜀(`Title (2023) - 2` 는 영화) |
| `seasonFolder` | 시즌 폴더 이름. 그룹 `n`(필수), `title`(선택) | `Season 01` · `시즌 2` · `S1` · `2기` · `Breaking Bad Season 1`(제목 포함) |
| `specialFolder` | 시즌 0(스페셜) 폴더 | `Specials` · `스페셜` · `특집` |
| `specialSuffix` | 스페셜 폴더 안 파일 제목 끝에서 뺄 낱말 | `겨울 항구 스페셜 01화` → `겨울 항구` |
| `titleStrip` | 제목 끝에서 지울 꼬리: 합본·회차 범위·`최종` | `1-2회 합본` · `합본` · `1-2회` · `최종` |
| `titleDate` | 제목 끝의 방송 날짜(그룹 `date`) — 제목에서 빼고 라벨 날짜로 | `예능 060506` + `e001` |
| `titleSeason` | 제목 끝 `시즌N`/`Season N` → 시즌 노드 (방송 클립 프로그램명에도 사용) | `슈가맨 시즌2.E19` → 시리즈 `슈가맨` › 시즌 2 |
| `trailTag` | `제목 01 <꼬리>` 형태에서 번호 뒤에 와도 되는 낱말 | `자체자막` · `완결` · `final` |
| `clipTail` · `clipProgramSep` | 방송 클립 이름 `[클립 제목] … [프로그램명 시즌4_English] _ KBS 220814 방송` — 끝의 `_ 채널 날짜 방송` 이 맞으면 마지막 `[...]` 의 `_` 앞이 시리즈, 클립 제목은 라벨, 날짜가 정렬. 채널 목록(KBS·MBC·SBS·JTBC·tvN·EBS·…)은 `clipTail` 안 | 신뢰도 `clip 0.8` |
| `noise` | 제목에서 뺄 잡음 낱말(대소문자 무시, 첫 낱말 제외). 영화는 첫 잡음부터 뒤를 버림 | `WEB-DL` · `BluRay` · `NEXT` · `한글자막` |
| `noisePattern` | 정규식 잡음(`g` 필수): 해상도·코덱(`-릴리스그룹` 포함)·오디오·비트 | `1080p` · `1920x1080` · `H.264-GRP` · `DDP5.1` · `5.1`·`2.0`·`7.1`·`6CH`(오디오 채널 — 회차로 읽히지 않게) |
| `idTag` | 이름 속 ID → TV key 가 `tmdb:123`·`imdb:tt…`·`tvdb:…`. 영화에는 쓰지 않음(ID 가 작품마다 달라 속편이 묶이지 않음) | `Show (2019) [tmdbid-99001]` · `{imdb-tt1234567}` |
| `extraFolder` | 이 이름의 폴더(경로 어느 단계든) 아래는 구성 밖 | `Extras` · `Featurettes` · `Trailers` · `부가영상` · `예고편` |
| `genericFolder` | 제목으로 쓰지 않을 일반 폴더 | `TV` · `Movies` · `드라마` · `다운로드` |
| `sample` | 샘플 크기 규칙: 최대 영상의 `maxShare` 이하이고 `maxBytes` 미만 | 8GB 옆 150MB 영상 → 구성 밖 (작은 회차가 큰 파일 옆에 있으면 같이 걸릴 수 있음) |
| `exclude` | 파일 이름이 맞으면 구성 밖 | `sample` · `trailer` · `예고편` · `VID_2024…` · `IMG_1234` · `녹화_…` |
| `genericName` | 영화 파일 이름이 일반 이름이면 폴더 이름을 제목으로 | `movie.mkv` · `CD1.mkv` · `본편.mkv` |
| `notMovie` | 연도 없는 숫자뿐인 이름은 영화가 아님(연도 꼴 `1917`·`2012`는 제외) | `1234567.mp4` |
| `sequel` | 영화 속편 표시(끝에서 제거) | `Starfall 2` · `Starfall II` · `Starfall Part 2` · `별빛 전쟁 4편` · `별빛전쟁3` · `Starfall 2 - Rising`(부제가 붙은 속편 — 번호 뒤를 뗌) |
| `aliases` | 표기 변형(정규화 key 비교) → 표시 제목. 시리즈 제목과 영화 제목에 적용 | `"breaking bad": "브레이킹 배드"` · `"aliens": "에이리언 2"` |
| `confidence` | 판단 근거별 신뢰도. 최종값 = 회차 근거와 제목 근거 중 낮은 쪽 | `pattern 0.9` · `folderTitle 0.8` · `bareNumber 0.5`(→ 확인 필요) · `byOrder 0.4`(→ 확인 필요) · `clip 0.8` · `prefixFolder 0.7` · `prefixSiblings 0.5`(→ 확인 필요) · `numberedFolder 0.7` |
| `text` | 시즌 노드 표시 이름 | `시즌 {n}` · `스페셜` |
| `limits` | 형제 검사 상한(호출당 CPU)·다회차 범위·연도 허용 범위 | `maxSiblingsScanned 200` |

### 형제(같은 폴더) 맥락

- **영화 모음 폴더**(R1 에 해당하지 않을 때): 회차 패턴이 있는 형제가 없고 제목 key 가 2개 이상 다르면 모음 폴더로 보고 폴더 이름을 제목으로 쓰지 않습니다.
- **제목 + 번호 이름**(`드라마 01.mp4`, `드라마 16 자체자막.mp4`): 같은 접두의 번호 형제가 3개 이상이고 접두가 폴더 이름과 같으면 회차(`prefixFolder 0.7`). 폴더 이름이 다르면 0 채운(`01`)·10 이상 번호일 때만 확인 필요(`prefixSiblings 0.5`). 연도가 있는 이름(`Title 2 (2002)`)과 형제 2개 이하는 영화로 둡니다.
- **영화 분할 파일**(`splitPart`): `CD1`·`Disc 2`·`DVD1`·`_1`/`_2` 는 제목·속편 판정 전에 지워 같은 영화(같은 key·같은 정렬)가 됩니다. `Part 2` 는 속편 표시라 지우지 않습니다.
- **번호만 있는 파일**(`03.mkv`, `01 - 제목.mkv`): 시즌 폴더 안이거나 같은 폴더에 그런 영상이 2개 이상일 때만 회차로 봅니다. 신뢰도 0.5 → 확인 필요.
- **번호가 전혀 없는 회차**: 시즌 폴더 안에 번호 없는 영상만 2개 이상 있을 때(목록이 잘리지 않았을 때) 자연 정렬 이름 순서로 회차를 배정합니다. 신뢰도 0.4 → 확인 필요. 이름 순서는 방영 순서와 다를 수 있으므로 반드시 확인하세요.
- 형제 목록을 못 받으면(권한·범위 오류) 형제 없이 계속합니다.

## TMDB 연결 (3.0.0~, 선택)

> This application uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB.
> 이 앱은 TMDB 와 TMDB API 를 사용하지만 TMDB 가 보증·인증·승인한 것이 아닙니다.

이전의 별도 플러그인 tmdb-mapper(TMDB 메타데이터)의 기능을 이 플러그인이 흡수했습니다. 트리는 **항상** 만들어지고, TMDB 는 포스터·줄거리·출연 정보를 얹을 뿐입니다.

- **켜는 조건**: 설정 > 플러그인 > 시리즈 정리 카드의 TMDB 영역에서 **TMDB 전송에 동의**하고, TMDB API 키를 설정 파일에 넣어야 합니다. 동의 전·키 없음·오프라인·구 버전 앱에서는 `meta.status` 가 "허용 안 됨"으로 답해 `ref` 를 하나도 내지 않으므로 출력은 2.0.1 과 같습니다. `meta.tmdb` 권한은 권한 Dialog 가 아니라 이 동의로만 허용됩니다.
- 1단 노드(시리즈 또는 영화 제목)마다 TMDB 전체 검색(`multi`) **한 번**으로 후보를 받아(TV·영화·인물 중 TV·영화만 사용) 점수를 매깁니다. TV/영화를 미리 가르지 않고, 고른 후보의 종류(`tv`/`movie`)가 연결에 기록됩니다. **노드 key·제목은 파서 값만 쓰며 TMDB 에서 받은 제목은 노드에 넣지 않습니다.**
- 점수 = 질의와 후보 제목(번역 제목·원제)의 유사도(정규화 후 같으면 1.0, 아니면 문자 bigram Dice, 질의가 후보 제목에 포함되면 0.7~0.8). 0.9 미만이고 조회 언어가 en-US 가 아니면 en-US 로 한 번 더 비교합니다.
- `minConfidence`(기본 0.9) 이상이면 자동 연결, 0.7 이상은 **"확인 필요"**(설정 > 연결 변경에서 사용자가 확정), 그 아래는 연결 없음.
- **동명 작품**: 0.9 이상 후보가 둘 이상이면(TV·영화를 합쳐서 셈) 투표 수가 가장 많은 후보를 고르되 항상 "확인 필요"입니다. 최고 점수 후보와 현지화 제목(정규화 후 정확히 같은 것만)이 같은 후보가 있으면 원제가 달라 점수가 낮아도 동명으로 봅니다. 연결은 노드 입력(제목)과 호스트 캐시만으로 정해지며 파일 연도·회차 유무·폴더 같은 자산별 신호는 쓰지 않습니다(처리 순서에 따라 연결이 바뀌는 것을 막기 위함). 그 대가로 동명 TV·영화의 "확인 필요"가 늘어납니다.
- 제목 앞뒤의 편성 표기(`월화드라마`, `일밤 2부`, `… 특집`)와 제목 속 시즌 번호(`시즌 2`, `2기`)는 떼고 검색합니다. `비하인드`·`스페셜`·`에필로그`·`특별판`·`SP`·`하드털이`·`making cut` 로 끝나는 노드는 부모 작품으로 검색하되 항상 "확인 필요"입니다.
- 이름 속 `[tmdbid-1399]` 태그가 있으면 검색 없이 TV 1399 로 연결합니다(영화 ID 는 검색으로 넘어갑니다). `imdb`·`tvdb` 태그는 검색합니다.
- 시즌·회차: `episodeTitles` 가 켜져 있고 연결이 TV(또는 아직 판단 전)이면 시즌 노드·자산에 시즌·회차 번호를 붙입니다. 연결이 영화면 시즌 정보는 붙이지 않습니다.
- 캐시에 아직 없으면(`unavailable`) 오류 없이 연결을 비워 두고 반환합니다. 앱이 뒤에서 받아 둔 뒤 해당 자산을 다시 처리합니다.

### 보내는 것과 보내지 않는 것

| 구분 | 내용 |
|---|---|
| **TMDB 로 가는 것** | 검색 질의(정규화한 **시리즈·영화 제목**, **단독 영화 제목 포함**)와 언어, 연결된 작품의 id(상세·시즌 조회), 포스터 이미지 요청 |
| **가지 않는 것** | 파일 경로·파일 이름·자산 id·**연도**(검색에 연도를 쓰지 않음)·파일 내용·썸네일. 원본 미디어는 읽지도 보내지도 않습니다 |
| **제외되는 제목** | 내장 코드형 패턴(품번 `ABP-123`, FC2·1pon·carib·heyzo 등)과 설정의 `excludeTitlePatterns` 에 맞는 제목은 조회하지 않고 "연결 없음"으로 둡니다. `excludeFolders` 아래 자산은 그 자산으로는 조회하지 않습니다 |

- 전송 범위는 **라이브러리 그룹에 넣은 관리 폴더의 항목만**입니다. 그룹 어디에도 표시되지 않는 폴더의 항목은 조회하지 않습니다. 모든 폴더를 한 그룹에 넣으면 이 제한은 효과가 없습니다.
- 개인 영상(촬영본 등)이 있는 폴더는 그룹에 넣지 않거나 `excludeFolders` 로 제외하세요. 제외 패턴에 걸리지 않은 제목은 전송됩니다. 같은 제목의 노드가 제외 폴더 밖에도 있으면 그쪽 자산으로 조회될 수 있습니다.
- **API 키는 설정 파일(`MAMData\plugin-data\app.velio.series-mapper\settings.json`)에 평문으로 저장됩니다.** 플러그인 스크립트와 로그에는 전달되지 않지만 파일을 읽을 수 있는 사람은 볼 수 있습니다. 설정 파일은 DB 백업에 **포함되지 않으므로** PC 를 바꾸면 키를 다시 넣어야 합니다.
- TMDB 데이터(제목·줄거리·포스터)는 AI 분석 입력·임베딩에 쓰지 않습니다(TMDB 약관).

### TMDB 설정 키

| 키 | 형식 | 기본 | 역할 |
|---|---|---|---|
| `tmdbApiKey` | 문자열 | `""` | TMDB API 키(32자) 또는 읽기 토큰. **평문 저장**, 스크립트에 전달되지 않음 |
| `language` | `"ko-KR"` `"en-US"` `"ja-JP"` `"de-DE"` `"es-ES"` `"fr-FR"` | `""`(앱 언어) | 조회 언어. 목록에 없는 값은 앱 언어 |
| `minConfidence` | 0.0 ~ 1.0 | 0.9 | 자동 연결 기준. 0.6 미만은 설정과 무관하게 연결하지 않음 |
| `excludeTitlePatterns` | 정규식 문자열 목록(최대 50개·각 200자) | `[]` | 보내지 않을 제목. 잘못된 정규식은 무시 |
| `excludeFolders` | 관리 폴더 기준 상대 경로 접두 목록(최대 200개) | `[]` | 조회에서 제외할 폴더(대소문자 무시) |
| `episodeTitles` | `true`/`false` | `true` | 시즌·회차 정보 사용 |

형식이 맞지 않는 항목은 항목별로 기본값을 씁니다. 저장해도 이미 처리한 영상에는 반영되지 않으니 설정에서 **전체 다시 실행**을 하세요.

### TMDB 연결의 알려진 한계

- 단독 영화의 동명 작품 정밀도는 측정된 적이 없습니다. 연도를 쓰지 않으므로 동명 영화는 "확인 필요"로 가며, 연결 변경 Dialog 에서 확정해야 합니다.
- 노드 제목 표기가 다른 자산(`Spider-Man` / `Spider Man`)이 같은 key 로 합쳐지면 질의가 달라 연결이 어긋날 수 있습니다.
- 점수는 제목 유사도뿐이라 비슷한 이름의 다른 작품이 0.9 이상으로 보일 수 있습니다 — 자동 연결 결과도 연결 변경 Dialog 로 바꿀 수 있습니다.
- 개발 하네스(`scripts/tmdb-mapper-accuracy.mjs`, 이제 series-mapper 대상)의 수치는 **합성 응답** 기준 회귀 지표이며 실제 TMDB 정확도가 아닙니다. 실호출은 하지 않습니다.

## 설정 파일 (`settings.json`, 1.0.2~)

코드를 고치지 않고 **데이터 값**(파서용 3개 + TMDB 용 6개, 아래 "TMDB 설정 키")만 바꾸는 방법입니다. 설정 > 플러그인 > `series-mapper` 카드의 **[설정 열기]** 로 사용자 파일(`MAMData\plugin-data\app.velio.series-mapper\settings.json`)이 만들어지고 열립니다. 주석(`//`, `/* */`)과 끝 쉼표를 쓸 수 있습니다.

| 키 | 형식 | 역할 |
|---|---|---|
| `aliases` | 객체 `{ "표기 변형": "표시 제목" }` | 제목 통합 표에 더합니다. 같은 변형이면 이 값이 기본 표(`RULES.aliases`)보다 우선 |
| `extraNoise` | 문자열 배열 | 추가 잡음 낱말(대소문자 무시, 공백 없는 낱말, 파일 이름 첫 낱말 제외) |
| `extraGenericFolders` | 문자열 배열 | 제목으로 쓰지 않을 폴더 이름(정확히 같은 이름, 대소문자 무시) |

- 한도: `aliases` 1,000개(변형·표시 제목 각 200자 이하), 배열 200개(각 64자 이하). 넘거나 형식이 맞지 않는 항목은 무시됩니다(형식이 다른 키 전체는 기본값 사용).
- **저장해도 이미 처리한 영상에는 자동 반영되지 않습니다.** 설정에서 범위 내 전체 실행을 다시 해야 합니다. 앞에서 사용자가 직접 옮기거나 합친 결과는 유지됩니다.
- 판정 신뢰도(`minConfidence`)·회차 정규식·표시 문자열은 설정으로 바꿀 수 없습니다(그 부분은 아래 "수정해서 쓰기").
- 호스트가 설정을 주지 못하는 환경(구 버전 앱 등)에서는 빈 설정(기본 동작)으로 동작합니다. 판단은 `revision` 이 바뀔 때만 표를 다시 만듭니다.
- 이 파일은 DB 백업에 포함되지 않습니다. 필요하면 따로 보관하세요.
- **1.0.4**: 구성 선언 `excludeClassifiedBy`(영화↔TV 가 서로 분류한 자산을 상대의 "분류되지 않음"에서 뺌)가 들어가고, `movies` 의 `minMembers` 가 2 → 1 이 되어 1편뿐인 영화도 영화 트리에 편 1개짜리 노드로 나타납니다("분류되지 않음"에 쌓이지 않음). 트리 제목은 "TV 시리즈"·"영화 시리즈" → "TV"·"영화" 로 바뀌었습니다(내부 id 는 그대로). 설정 파일은 1.0.2~ 입니다. 동봉 자동 업그레이드는 **버전이 오를 때만** 다시 설치하므로 1.0.4 로 올라가면 새 선언이 반영되고, 패키지 변경(`main.js`·템플릿)을 감지해 **모든 영상이 한 번 다시 처리**됩니다(백그라운드, 결과는 기본 설정에서 이전과 같음). 1.0.1 에서 올라오는 경우에도 재처리는 한 번입니다. 자산당 호스트 호출은 3회(`settings.get` 포함)입니다.

- **2.0.0**: 구성 `tv`·`movies` 를 `series` 하나로 합치고(`excludeClassifiedBy` 제거 — 호스트 기능은 유지), 규칙 R1 을 넣었습니다. 구성 id 가 바뀌므로 이전 `tv`·`movies` 분류·사용자 수정(옮기기·합치기·이름 변경)은 이어지지 않고, 업그레이드 시 호스트가 사라진 구성의 데이터를 지운 뒤 모든 영상이 `series` 로 한 번 다시 처리됩니다(백그라운드). 권한 변화는 없습니다.
- **2.0.1**: 한국어 `N부`·`제N부` 회차 표기(`발리에서_생긴일_01부`)를 인식합니다. 날짜가 있는 방송(`가요대축제.231215.1부`)은 지금처럼 날짜로 정렬하고, `20부작` 같은 낱말은 회차로 읽지 않습니다. 두 편짜리 영화 `외계+인 1부`·`2부` 는 시리즈 하나(E01·E02)로 묶입니다. 버전이 오르므로 동봉 자동 업그레이드 뒤 기존 영상이 한 번 다시 판정됩니다(백그라운드).

- **3.0.0**: TMDB 연결(별도 플러그인 tmdb-mapper)을 흡수합니다. 파서는 2.0.1 과 같고(트리 key 도 같음), 권한 `meta.tmdb`·비밀 `tmdbApiKey`·설정 6개 키(`tmdbApiKey`·`language`·`minConfidence`·`excludeTitlePatterns`·`excludeFolders`·`episodeTitles`)가 추가됩니다. 트리 제목은 "시리즈" 그대로입니다. TMDB 동의 전에는 2.0.1 과 같은 출력이며 호스트 호출만 `meta.status` 1회 늘어납니다. 패키지 해시가 바뀌므로 업그레이드 뒤 기존 영상이 한 번 다시 처리됩니다(백그라운드).

## 수정해서 쓰기

1. 설정 > 플러그인에서 `series-mapper` 카드의 `⋯` > **편집용 복사본 만들기…** 로 원하는 폴더에 소스를 복사합니다(관리 폴더·MAMData 안은 거부됩니다).
2. 복사본의 `main.js` 맨 위 `RULES` 만 고칩니다. 예: `aliases` 에 `"표기 변형": "표시 제목"` 추가, `noise` 에 릴리스 그룹 이름 추가.
3. **폴더에서 설치** 로 같은 id(`app.velio.series-mapper`)를 설치하면 출처가 "사용자 설치"로 바뀝니다. 이후 앱 업데이트가 이 플러그인을 자동으로 바꾸지 않습니다(사용자 수정 유지). 기본 제공본으로 되돌리려면 "기본 제공본으로 되돌리기"(다시 설치)를 씁니다.
4. `plugin.json` 의 id 를 바꿔 설치하면 별도 플러그인으로 동작하고 별도 트리가 생깁니다.
5. 타입 점검: 복사본 폴더에서 `tsc --ignoreConfig --noEmit --allowJs --checkJs main.js` (같은 폴더의 `plugin-api.d.ts` 를 참조).

규칙을 고친 뒤에는 설정에서 범위 내 전체 실행을 해야 기존 파일에도 반영됩니다. 앞에서 사용자가 직접 옮기거나 합친 결과는 유지됩니다.

## 한계

- 트리는 오프라인 휴리스틱입니다. TMDB 는 동의했을 때만 연결에 쓰이고(노드 key·제목에는 쓰지 않음), NFO 파일은 읽지 않습니다. 파일 이름과 폴더 이름이 틀리면 결과도 틀립니다.
- 영화 시리즈는 **같은 제목 + 속편 표시**일 때만 한 노드로 묶입니다(최소 2편). 1편뿐인 영화는 1.0.4~ 제목 노드 하나로 영화 트리에 그대로 나타납니다. 제목이 다른 속편(`Aliens`)은 `aliases` 로 맞춰야 합니다. 같은 영화의 중복 릴리스·분할 파일(`CD1`·`Disc 2`·`_1`)은 같은 key·같은 정렬 값이라 시리즈(2개 이상)로 보이지 않습니다. 연도 없는 파일과 연도 있는 파일은 정렬 값이 달라 같은 영화여도 따로 셉니다.
- 스페셜 폴더 안 파일 이름의 제목 끝 `스페셜`(`겨울 항구 스페셜 01화`)은 `specialSuffix` 로 제목에서 뺍니다. 폴더 밖의 스페셜은 여전히 다른 시리즈가 될 수 있습니다.
- 같은 key 에 제목 표기가 다르면 마지막으로 처리된 표기가 노드 이름이 됩니다(별칭 표로 통일).
- 정확도는 합성 코퍼스(`test/corpus/`) 기준입니다. 개발용 측정: `node scripts/series-mapper-accuracy.mjs` (V8 기준 빠른 확인 — 권위 있는 실행은 실제 QuickJS 워커를 쓰는 Rust 시험).

---

## English summary

**3.0.0 also contains the former tmdb-mapper**: optional TMDB poster/overview linking that runs only after you consent to TMDB in Settings > Plugins and provide an API key (stored in plain text in `MAMData\plugin-data\app.velio.series-mapper\settings.json`, not in the DB backup). Without consent the output is identical to 2.0.1 (no `ref` at all). Titles (never file paths, names or years) are sent to TMDB; keys: `tmdbApiKey`, `language`, `minConfidence`, `excludeTitlePatterns`, `excludeFolders`, `episodeTitles`. This application uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB.

`series-mapper` is a bundled, off-by-default plugin that groups videos into **TV series › season › episode** or a one-level **title node** (no episode) in ONE structure provider, `series` — TV and movies are not distinguished — using file and folder names only. No network, never opens the file; it uses only `asset.get` (name, size, managed-folder-relative path) and `asset.siblings` (same-folder files), 2 host calls per asset.

- **Customize**: Settings > Plugins > `⋯` > *Create editable copy…*, edit the `RULES` block at the top of `main.js`, then *Install from folder* with the same id. The plugin becomes "user-installed" and stops auto-updating. Change the id in `plugin.json` to run it as a separate plugin with its own trees.
- **RULES**: `episode` (patterns such as `S01E03`, `1x03`, `E123.240101`, `3화`), `seasonFolder`/`specialFolder`, `noise`/`noisePattern`, `idTag` (`[tmdbid-123]` → key `tmdb:123`, TV only), `extraFolder`, `genericFolder`, `sample` (≤ 5% of the largest sibling and < 200 MB → outside), `exclude`, `genericName`, `notMovie`, `sequel`, `aliases`, `confidence`, `text`, `limits`.
- **Confidence** below 0.6 lands in "needs review": bare numbers (0.5) and name-ordered episodes (0.4).
- **R1 (2.0.0)**: without an episode pattern, ≥3 `01.Title`/`02 Title` videos with distinct numbers in one folder become episodes of a series named after the folder (confidence 0.7). Not applied in generic folders (`movie`, `영화`, `Downloads`, plus `extraGenericFolders`), season folders, or when the sibling list is truncated; names with a year are not counted. Same-title TV and movie share one node (key = title).
- **2.0.0**: `tv` + `movies` merged into `series`; `excludeClassifiedBy` dropped (host support stays). The provider id change discards old `tv`/`movies` classifications and user edits; the host removes the vanished providers' derived data on upgrade and every video is re-processed once.
- **2.0.1**: Korean `N부` / `제N부` episode notation (`Title_01부`) is recognised after the date rule, so date-first broadcasts (`show.231215.1부`) still sort by date; words like `20부작` (followed by Hangul) are not read as episodes. Two-part films (`외계+인 1부`/`2부`) now merge into one series. Existing videos are re-judged once after the bundled auto-upgrade.
- **Limits**: heuristics only; a title node groups ≥ 2 members with the same title plus a sequel marker (use `aliases` for differently titled sequels), while a lone film is shown as its own one-file node; accuracy figures come from the synthetic corpus in `test/corpus/`.
- **Settings (1.0.2)**: *Open settings* on the plugin card creates `MAMData\plugin-data\app.velio.series-mapper\settings.json` (comments allowed) with three data keys: `aliases` (`{ "variant": "display title" }`, wins over the built-in table), `extraNoise` and `extraGenericFolders` (string arrays). Limits: 1,000 aliases (200 chars each), 200 items per list (64 chars each); excess/invalid items are ignored. Saving does not re-process videos already handled — run "all in scope" again. The file is not in the database backup. 3 host calls per asset (incl. `settings.get`).
- **1.0.4**: adds the structure declaration `excludeClassifiedBy` (movies and TV hide assets the other tree already classified from their "Unclassified" node) and lowers `movies` `minMembers` from 2 to 1, so a lone film appears as its own node in the Movies tree instead of piling up in "Unclassified". Tree titles are now "TV" and "Movies" (ids unchanged). The bundled auto-upgrade reinstalls only when the version increases, so 1.0.4 is what delivers these declarations; the upgrade re-processes every video once (background), also when coming from 1.0.1.
- **1.0.1**: handles compilation tags (`1-2회 합본`), a date before the episode token, `Title 01` files whose prefix equals the folder name (≥3 numbered siblings), YouTube-style broadcast clips (`[clip] … [Program 시즌4_English] _ KBS 220814 방송`), audio channel tokens (`5.1 - 2.0`), and collapses duplicate releases / split files (`CD1`, `_1`) of one film into the same key and sort value.
