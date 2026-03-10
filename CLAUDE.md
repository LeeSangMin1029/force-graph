# Swarm AI

## 금지 사항

- **Explore 에이전트 절대 사용 금지**: `subagent_type="Explore"` 사용하지 않음. 직접 Glob/Grep/Read 또는 v-hnsw 사용.
- **v-hnsw 코드 검색 시 `find` 사용 금지**: 코드베이스 검색에는 code-intel 전용 커맨드 사용. `find`는 자연어 퍼지 검색 전용.
  - 구조 분석: `def`, `refs`, `symbols`, `stats`
  - 그래프 탐색: `impact` (callers BFS), `gather` (callees+callers 통합), `trace` (경로)
  - Reasoning: `detail` (설계 판단/이력 조회·추가)
  - `--include-tests` 로 테스트 포함, `--detail` 로 reasoning 포함

## 에이전트 스폰 규칙

- **모든 에이전트 프롬프트에 v-hnsw 사용 지시 포함 필수**. 아래 블록을 에이전트 프롬프트 끝에 항상 추가:
  ```
  ## v-hnsw 코드 검색 (필수)
  코드베이스 탐색 시 전체 파일을 읽지 말고 v-hnsw code-intel 커맨드를 사용해라.
  DB 경로: .v-hnsw-code.db
  - 심볼 정의: v-hnsw def <db> <symbol>
  - 참조 검색: v-hnsw refs <db> <symbol>
  - 호출 그래프: v-hnsw gather <db> <symbol> --depth 2
  - 영향 분석: v-hnsw impact <db> <symbol> --depth 2
  - 전체 파일 대신 줄 범위만 읽어라: Read file_path offset=N limit=M
  ```

## 비전

speckit(스펙→플랜→태스크 생성) + swarm-ai(태스크 자율 실행→검증→완성품) = **자율 소프트웨어 개발 시스템**

## 현재 단계

007-gui 브랜치 작업 중. 상세 로드맵: `docs/architecture/README.md`

## 용어 규칙

정식 용어 사전: `docs/architecture/glossary.md`

- **Spec** = 독립 기능 단위 (`specs/{name}/`). ~~Blueprint~~, ~~Branch(스펙 분해)~~ 사용 금지
- **Task** = 원자적 작업 (T001). **Phase** = tasks.md 내 실행 그룹. ~~Wave~~ 사용 금지
- **Branch** = git branch만 의미. 스펙 분해 계층으로 사용하지 않음
- **Task Workspace** = Hardlink Farm 격리 환경. **Cargo Workspace** = Rust 멀티크레이트 구조
- **Task Context** = `context/T001.md` (에이전트용 구현 가이드). **Constitution** = 프로젝트 원칙

## 기술 스택

- **Rust** workspace: `swarm-core`(타입/파서), `swarm-cli`(CLI), `gw-core`(git workspace lib), `gw-cli`(gw 바이너리)
- serde derive, tracing, tokio, clap derive, thiserror
- clippy `all=deny` + `pedantic=warn`, `unsafe_code="warn"`
- 빌드: `x86_64-pc-windows-msvc`, crt-static

## Rust 코딩 규칙

- `&T` 우선, `.clone()` 최소화. payload-less enum → `Copy`
- `Result<T, E>` + thiserror `#[from]`. `unwrap()` 금지
- `#[expect(clippy::lint)]` > `#[allow]`
- iterator 우선, 루프 내 `.clone()` 금지
- imports: std → 외부 → workspace → crate
- 전체 규칙: `C:\Users\skswo\.agents\skills\rust-best-practices\SKILL.md`

### clippy pedantic 사전 준수 (all=deny, pedantic=warn)

**함수 시그니처**:
- `&str` > `&String`, `&Path` > `&PathBuf`, `&[T]` > `&Vec<T>` (needless_pass_by_value)
- 반환값 없는 `fn(&self)` → `&self` 실제로 사용하는지 확인 (unused_self)
- `impl AsRef<Path>` 등 제네릭은 필요할 때만 (only 2+ call sites)

**표현식/패턴**:
- `format!("{x}")` > `format!("{}", x)` (uninlined_format_args)
- `for x in &v` > `for x in v.iter()` (explicit_iter_loop)
- `String::new()` > `"".to_string()` (manual_string_new)
- `Type::default()` > `Default::default()` (default_trait_access)
- if-let > single-arm match (single_match, single_match_else)
- `if cond` > `if !cond { } else { }` (if_not_else)
- 동일 match arm 병합 (match_same_arms)
- 표현식 끝 `;` — 반환값 없으면 세미콜론 (semicolon_if_nothing_returned)

**타입/캐스팅**:
- `u32 as usize` 등 캐스팅 시 truncation/sign_loss/precision_loss → `#[expect(clippy::cast_*)]` + 근거 주석
- `use foo::*` 금지 (wildcard_imports) — 명시적 import만
- doc comment 내 코드 항목은 backtick으로 감싸기 (doc_markdown)

**이 프로젝트 opt-out (allow → 신경 쓸 필요 없음)**:
- `module_name_repetitions`, `must_use_candidate`, `missing_errors_doc`, `missing_panics_doc`
