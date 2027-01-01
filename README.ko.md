# rwml

[English](README.md) | **한국어**

**레거시와 최신 Microsoft Word 문서를 함께 다루는 하나의 Rust 네이티브 툴킷.**

`.doc`과 `.docx`를 하나의 문서 모델로 읽습니다. 서식이 있는 `.docx`를 새로 만들고,
수정하지 않은 패키지 파트를 보존하면서 기존 DOCX 패키지를 편집하며, 시맨틱 텍스트
내보내기와 네이티브 PDF 미리보기를 제공합니다. 서버 업로드 없이 브라우저에서 바로
실행되는 [라이브 웹 뷰어](https://hyunjojung.github.io/rwml/)([`viewer/README.md`](viewer/README.md))로
체험할 수 있습니다.

[![Crates.io](https://img.shields.io/crates/v/rwml.svg)](https://crates.io/crates/rwml)
[![Docs.rs](https://docs.rs/rwml/badge.svg)](https://docs.rs/rwml)
[![PyPI](https://img.shields.io/pypi/v/rwml-py.svg)](https://pypi.org/project/rwml-py/)
[![npm](https://img.shields.io/npm/v/rwml-wasm.svg)](https://www.npmjs.com/package/rwml-wasm)
[![Live viewer](https://img.shields.io/badge/live-viewer-176b3a.svg)](https://hyunjojung.github.io/rwml/)
[![CI](https://github.com/HyunjoJung/rwml/actions/workflows/ci.yml/badge.svg)](https://github.com/HyunjoJung/rwml/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![MSRV](https://img.shields.io/badge/MSRV-1.88%20(render%201.92)-orange.svg)

코어 라이브러리는 JVM, Apache POI, Microsoft Office 자동화, 외부 프로세스를
필요로 하지 않습니다. 한국어 cp949를 포함한 레거시 코드페이지를 프로세스 안에서
처리하며, 손상되었거나 지원하지 않는 입력에 대해 panic 대신 처리 범위가 제한된
파서와 타입 오류를 반환합니다.

```sh
cargo add rwml@0.3.0
```

## rwml을 쓰는 이유

- **두 세대 Word 형식을 위한 하나의 모델.** `Document::open`이 바이트에서
  DOC/DOCX를 자동 판별하고 동일한 문단, 런, 표, 이미지, 필드, 각주·미주,
  메타데이터, 진단 및 내보내기 API를 제공합니다.
- **원본 보존을 전제로 한 DOCX 편집.** 지원하는 편집은 실제로 변경한 XML이나
  미디어 파트만 다시 직렬화합니다. 편집 없이 열고 저장하면 모든 패키지 파트의
  페이로드가 바이트 단위로 유지됩니다.
- **Rust 네이티브.** 레거시 OLE2/FIB/piece-table 파싱과 OOXML/OPC 파싱을
  Office, LibreOffice, Java, 별도 실행 파일 없이 프로세스 안에서 수행합니다.
- **명시적인 충실도.** 지원하지 않거나 레이아웃에 의존하는 콘텐츠는 완전히
  해석된 것처럼 숨기지 않고 캐시 값이나 원본 파트를 보존하며, 타입이 지정된
  사유와 경고를 함께 제공합니다.
- **네이티브 미리보기 출력.** 선택적 렌더러가 외부 변환기 없이 선택 가능한
  텍스트를 조판하고 서브셋 폰트를 임베드하며, 한국어/CJK 및 제한된 RTL
  콘텐츠를 포함한 PDF를 생성합니다.
- **가벼운 코어 의존성.** 레거시 DOC 전용 빌드는 `cfb`, `encoding_rs`,
  `thiserror`만 사용하며, DOCX와 렌더링은 선택적으로 추가되는 Cargo 기능입니다.

## 형식 지원

| 입력 | `DocModel` 읽기 | 생성 또는 변환 | 원본 보존 편집 | 내보내기 및 미리보기 |
|---|:---:|:---:|:---:|---|
| `.doc` (Word 6.0 / 95 / 97–2003) | 지원 | `.docx`로 변환 | 미지원 | 텍스트, Markdown, HTML, PDF 미리보기 |
| `.docx` | 지원 | 서식 포함 `.docx` 생성 | 지원 | 텍스트, Markdown, HTML, PDF 미리보기 |
| Rust에서 구성한 `DocModel` | 이미 모델링됨 | 서식 포함 `.docx` 생성 | 해당 없음 | Markdown, HTML, PDF 미리보기 |

형식, MSRV, 플랫폼, CLI 및 PDF 경계의 자세한 기준은
[Compatibility(English)](docs/compatibility.md)에서 확인할 수 있습니다.

### 공통 문서 인터페이스

원본 형식에 따라 파서는 달라지지만 애플리케이션이 사용하는 모델은 같습니다.

| 필요한 작업 | API |
|---|---|
| 검색 가능한 텍스트 | `extract_text`, `Document::text` |
| 구조화된 문서 모델 | `Document::model`, `DocModel`, `Block`, `Paragraph`, `Table` |
| 시맨틱 내보내기 | `Document::to_markdown`, `Document::to_html` |
| 필드와 이미지 | `Document::fields`, `Document::images` |
| 기능 및 불완전성 진단 | `Document::report`, `Document::content_warnings`, `rwml diagnose` |
| 새 문서 작성 | `DocBuilder`, `write_docx`, `try_write_docx` |
| 패키지 보존 편집 | `Document` 편집 메서드, `EditSession`, `save` |
| 브라우저/Node 검사 | `rwml::wasm`, `rwml-wasm`, `examples/wasm-demo/` |

Rust 밖에서는 같은 모델을 `rwml-wasm`(Node.js·브라우저), PDF 미리보기까지 제공하는
네이티브 Node.js용 `rwml-native`, Python용 `rwml-py` 패키지로 배포합니다. 자세한
내용은 [WASM 패키지 API(English)](bindings/wasm/npm/README.md),
[WASM 응답 계약(English)](docs/wasm-response-contracts.md),
[네이티브 Node 패키지 가이드(English)](bindings/node/README.md),
[Python 패키지 가이드(English)](bindings/python/README.md),
[npm 배포 가이드(English)](docs/npm-release.md)를 참고하세요.

## 빠른 시작

Rust, CLI, WASM별 5분 시작 가이드는
[First success(English)](docs/first-success.md)에서 확인할 수 있습니다.

### DOC 또는 DOCX 읽기

```rust
let bytes = std::fs::read("report.docx")?;
let doc = rwml::Document::open(&bytes)?;

println!("{}", doc.to_markdown());
println!("{}", doc.report().to_json());

let model = doc.model();
for block in &model.blocks {
    // Paragraph, Table, Image, Chart, PageBreak, or SectionBreak
}
```

일반 텍스트 인덱싱에는 더 짧은 경로를 사용할 수 있습니다.

```rust
let text = rwml::extract_text(&std::fs::read("legacy.doc")?)?;
```

### Markdown과 HTML의 이미지 처리

`Document::to_markdown()`, `to_html()`, `rwml convert`는 추출된 PNG, JPEG,
GIF, BMP, TIFF, WebP 바이트를 base64 `data:` 이미지 대상으로 인라인 포함합니다.
이미지는 문서 순서를 유지하며, 이미지를 포함한 Markdown 표는 텍스트와 이미지의
혼합 배치를 유지하기 위해 HTML 표로 출력됩니다. 별도 에셋 파일을 디스크에 쓰지
않으며 문자열 반환 API도 바뀌지 않습니다.

출력에는 문서에 등장하는 이미지가 각각 포함되며, base64 인코딩으로 바이트 크기가
약 3분의 1 늘어납니다. 실제 표시 여부는 뷰어의 이미지 형식 및 data-URI 지원에
따르며, 내보내기 단계에서 이미지를 재인코딩하지 않습니다. 바이트가 없거나
지원하지 않는 미디어 형식(SVG, 메타파일, 내부 raw 픽셀 포함)은 빈 링크 대신
눈에 보이는 `[image unavailable: ...]` 자리표시자로 출력됩니다. 별도 이미지
파일이 필요하면 `Document::images()`로 바이트를 꺼내 직접 안전한 파일명과 경로로
저장하세요.

### 서식이 있는 DOCX 만들기

```rust
let model = rwml::DocBuilder::new()
    .title("Quarterly operations report")
    .heading(1, "Summary")
    .paragraph("Generated without Word, a JVM, or a template.")
    .numbered_list(["Open the source", "Build the model", "Write DOCX"])
    .build();

std::fs::write("report.docx", rwml::write_docx(&model))?;
```

### 기존 DOCX 편집하기

```rust
let mut doc = rwml::Document::open(&std::fs::read("template.docx")?)?;

doc.replace_body_text("DRAFT", "FINAL")?;
doc.fill_template_fields([
    ("client-name", "Acme & Co"),
    ("report-period", "2026 Q3"),
])?;

let touched = doc.edited_parts();
std::fs::write("final.docx", doc.save()?)?;
println!("updated package parts: {touched:?}");
```

### CLI 및 PDF 미리보기

```sh
cargo install rwml --version =0.3.0 --locked

rwml extract file.docx
rwml convert legacy.doc md
rwml diagnose file.docx
rwml to-docx legacy.doc converted.docx
```

PDF 지원은 조판 및 PDF 스택을 추가하므로 선택 기능입니다. `bundled-fonts` 기능은
한국어·한자, 아랍어, 히브리어를 위한 결정적 OFL Noto 서브셋을 함께 제공합니다.

```sh
cargo install rwml --version =0.3.0 --locked --features bundled-fonts
rwml to-pdf file.docx preview.pdf --report-json render.json
```

렌더러는 결정적 미리보기/리포트 렌더러이며 Microsoft Word 레이아웃 엔진이
아닙니다. 페이지 나눔에 민감한 용도로 사용하기 전에
[호환성과 한계](#호환성과-한계)를 확인하세요.

0.1.5부터 폰트 격리 진단 API가 추가되었습니다.
`try_render_pdf_with_fixed_fonts_and_report`와
`Document::try_to_pdf_with_fixed_fonts_and_report`는 호출자가 전달한 폰트만
사용하며 표시해야 할 글리프 리소스가 없으면 오류를 반환합니다. `to_pdf` 예제는
순서대로 지정하는 `--font` 경로를 지원하며, 자세한 내용은
[진단 폰트 계약(English)](corpus/public/oracle/README.md#font-isolated-native-pdfs)을
참고하세요. 일반 렌더링과 `bundled-fonts` API는 기존처럼 시스템 폴백을 허용합니다.

### Node.js와 브라우저

WASM 패키지를 설치하면 Rust 툴체인이나 설치 스크립트 없이 Node.js 20
이상(CommonJS 및 ESM)에서 같은 API를 사용할 수 있습니다.

```sh
npm install rwml-wasm
```

```js
import { readFileSync } from "node:fs";
import { toMarkdown } from "rwml-wasm";

console.log(toMarkdown(readFileSync("report.docx")));
```

`rwml-wasm`은 `.doc`, `.docx`, `.rtf`를 읽고 텍스트, HTML, JSON 진단과 함께
`toDocx` 변환, 패키지 보존 `editDocx` 편집을 제공합니다. PDF 렌더러는 포함하지
않습니다. 브라우저 코드에서는 `rwml-wasm/web` 진입점을 초기화해 사용하세요.
초기화, 타입 오류, 32 MiB 입력 제한은
[패키지 가이드(English)](bindings/wasm/npm/README.md)를 참고하세요.

Node.js에서 PDF 미리보기가 필요하면 네이티브 바인딩 `rwml-native`를 설치하세요.
Linux(glibc, x64·arm64), macOS(x64·arm64), Windows(x64)용 미리 빌드된 바이너리를
제공합니다.

```sh
npm install rwml-native
```

```js
import { writeFileSync } from "node:fs";
import { openPath, hasRenderSupport } from "rwml-native";

const doc = openPath("report.docx");
console.log(doc.toMarkdown());
if (hasRenderSupport()) writeFileSync("report.pdf", doc.toPdf());
```

자세한 내용은 [네이티브 Node 패키지 가이드(English)](bindings/node/README.md)와
[릴리스 가이드(English)](docs/node-release.md)를 참고하세요. `rwml` CLI로도 PDF를
렌더링할 수 있습니다.

### Python

PyPI에 배포된 휠은 Rust 툴체인, JVM, LibreOffice 없이 설치됩니다. 배포 이름은
`rwml-py`, import 이름은 `rwml_py`입니다.

```sh
pip install rwml-py
```

```python
import rwml_py

doc = rwml_py.open_path("report.docx")  # 또는 rwml_py.open(bytes)
print(doc.text())                       # 정규화된 일반 텍스트
print(doc.to_html())                    # 시맨틱 HTML
print(doc.to_markdown())                # GitHub-Flavored Markdown

# 패키지 보존 .docx 편집 (건드리지 않은 ZIP 파트는 바이트 그대로 유지)
doc.replace_body_substring("Draft", "Final")
doc.set_core_property("title", "Final Report")
doc.save_path("report-final.docx")

# 레거시 .doc 또는 .rtf 문서를 .docx로 변환
docx_bytes = rwml_py.open_path("legacy.doc").to_docx()

# 네이티브 PDF 미리보기 (미리 빌드된 휠에 포함)
if rwml_py.has_render_support():
    pdf_bytes = doc.to_pdf()
```

`rwml_py.open(data)`, `rwml_py.extract_text(data)`, `rwml_py.to_pdf(data)`도
제공합니다. 문서, 제한, 읽기 전용, 편집, 기능, I/O 오류는 모두 `.kind`,
`.message`, `.details`를 가진 `rwml_py.RwmlError`로 발생합니다. 미리 빌드된
`abi3` 휠은 Python 3.9 이상에서 Linux(x86_64, aarch64), macOS(x86_64, arm64),
Windows(x86_64)를 지원하며 `render`, `bundled-fonts` 기능이 포함되어 `to_pdf()`가
바로 동작합니다. 자세한 내용은
[Python 패키지 가이드(English)](bindings/python/README.md)와
[릴리스 가이드(English)](docs/python-release.md)를 참고하세요.

## 보존 편집

패키지 보존 편집은 읽기보다 의도적으로 좁은 범위를 다룹니다. 열린 DOCX는 공통
모델과 함께 원본 OPC 패키지와 XML 트리를 유지합니다. 지원하는 변경만 해당 파트를
갱신하며, 무관한 필드, 도형, 콘텐츠 컨트롤, 메모, 변경 내용 추적, 테마, 사용자
지정 XML 및 모델링되지 않은 기타 콘텐츠는 패키지에 그대로 남습니다.

편집 표면은 텍스트, 필드, 콘텐츠 컨트롤, 메모, 각주·미주, 이미지, 메타데이터,
표, 하이퍼링크 및 제한된 본문 블록 조작을 다룹니다. 기능 검사(`edit_capability`)가
패키지 구조를 보존할 수 없는 편집을 차단합니다. `edited_parts()`는 현재 문서에서
변경된 파트를 보고하며, `EditSession`은 여러 편집을 묶어 커밋하고 읽기 뷰를
갱신하는 트랜잭션 경로를 제공합니다. 자세한 내용은
[Preservation(English)](docs/preservation.md)을 참고하세요.

새 DOCX 생성은 별도의 경로입니다. `write_docx`는 지원하는 `DocModel`을
직렬화하며, 다른 패키지의 알 수 없는 파트를 보존한다고 가정하지 않습니다.

## 검증

버전 `0.3.0`은 [crates.io](https://crates.io/crates/rwml/0.3.0)와
[docs.rs](https://docs.rs/rwml/0.3.0/rwml/)에 배포되어 있습니다. 정확한 크레이트,
체크섬, 공개 위생 감사 결과, 추출 벤치마크, 렌더 검증, 리비전 고정 매니페스트는
[`v0.3.0` 릴리스](https://github.com/HyunjoJung/rwml/releases/tag/v0.3.0)에
첨부되어 있습니다.

| 릴리스 | 안전성 및 툴체인 | 공개 릴리스 근거 |
|---|---|---|
| `0.3.0` / MIT | `unsafe` 금지; 코어 MSRV 1.88; `render` MSRV 1.92 | DOCX 픽스처 21개, 렌더 페이지 27쪽, 생성된 DOC 오라클 픽스처 3개, 태그 고정 패키지 매니페스트 |

릴리스 계약은 재배포 가능한 공개 입력만 사용합니다.

| 게이트 | 공개 입력 | 릴리스 검사 |
|---|---|---|
| DOCX 파싱 및 보존 | 생성되었거나 허용 라이선스인 문서 21개 | 예상 진단 일치, 열기/저장 파트 안정성, 제한된 편집 검증 |
| 레거시 DOC 추출 | 생성된 Word 97–2003 문서 3개 | Apache POI 5.2.3 및 LibreOffice 26.2.3.2 텍스트 오라클 정확 일치 |
| PDF 미리보기 | 동일한 21개 문서 매니페스트, 27쪽 | 텍스트 재현율, 페이지 수, 시각 요약, 건너뛴 입력 0건 |
| 공개 위생 감사 | 소스 트리 및 제한된 Office 패키지 검사 | 파일명, 메타데이터, 텍스트 파트, 코퍼스 출처 및 라이선스 점검 |

입력과 출처는 [`corpus/public/`](corpus/public)에 있습니다. 빠른 공개 검사는 아래
명령으로 실행합니다.

```sh
python3 scripts/gen_public_corpus.py --check
cargo test --test public_corpus
cargo test --features render --test public_corpus
```

<!-- public-corpus-summary:ko:start -->
**외부 공개 말뭉치(2026-12-31):** 고정 커밋 공개 Word 파일 327개
(Apache POI 및 `python-docx` 출처 `.doc` 159개, `.docx` 168개)
중 300개를 열었고 27개는 예상된 거절입니다.
예상 밖 실패는 0건, 예상 밖 수용은 0건입니다 (`rwml corpus-report`).
<!-- public-corpus-summary:ko:end -->

PR CI는 기능/MSRV 매트릭스, 포맷팅, 엄격한 Clippy, 문서 빌드, 의존성 감사,
퍼징 타깃 빌드, WASM 스모크 테스트, Python 릴리스 도구 테스트를 추가로 실행합니다.
자세한 검증 체계는 [Validation(English)](docs/validation.md)과
[CONTRIBUTING.md](CONTRIBUTING.md#validation-by-change-area)를 참고하세요.

## 벤치마크

**고정 커밋 공개 Word 파일 416건**(`apache/poi@03550aa1`, `jgm/pandoc@8df700c4`,
34.39 MB — `.docx` 248, `.doc` 160, `.docm` 4, `.dotx` 4)을 대상으로 주요
Rust Word 크레이트와 정면 LTO 실측을 수행했습니다(`rustc 1.95.0`, Windows 10
x86_64, Intel Core i7-6700, 단일 스레드). 전체 방법론, 확장자별 세부 수치,
대표 대형 파일 및 재현 절차는 [Benchmarks(English)](docs/benchmarks.md)에
정리되어 있습니다.

### 신뢰성 및 무손실 보존 편집

| 크레이트 | Word 오픈 (416건) | OOXML 오픈 (256건) | 읽기 / 저장 패닉 | 무편집 `open → save` ZIP 파트 100% 바이트 일치 (유효 ZIP 239건) |
|---|---:|---:|---:|---:|
| **`rwml`** `0.3.0` (`4bab970b`) | **389 (93.5%)** | **240 (93.8%)** | **0 / 0** | **238 / 238 (100%)** |
| `office_oxide` `0.1.17` | 394 (94.7%) | 240 (93.8%) | 0 / 0 | 0 / 239 (0%) |
| `docx-rs` `0.4.22` | — *(`.doc` 미지원)* | 232 (90.6%) | 1 / 64 | 0 / 169 (0%) |
| `docx-rust` `0.1.11` | — *(`.doc` 미지원)* | 229 (89.5%) | 0 / 0 | 0 / 228 (0%) |

### 속도 (7회 인터리브 중앙값, 파일 I/O + 파싱 + 텍스트 추출)

| 측정 경로 | 공통 OOXML (`N = 209`) 중앙값 / 평균 / 기하평균 | 대형 OOXML (`oo ≥ 5 ms`, `N = 12`) 중앙값 / 평균 / 기하평균 | 대형 Word (`oo ≥ 5 ms`, `N = 23`) 중앙값 / 평균 |
|---|---:|---:|---:|
| **`rwml` (`extract_text`)** | **0.32** / **1.10** / **0.44 ms** | **3.73** / **10.45** / **5.60 ms** | **3.16** / **8.80 ms** |
| **`rwml` (`Document::open`)** | **0.77** / **1.96** / 0.90 ms | **6.49** / **18.76** / **8.06 ms** | **6.51** / **14.11 ms** |
| `office_oxide` `0.1.17` | 1.55 / 3.08 / 1.78 ms | 6.82 / 26.02 / 11.16 ms | 8.14 / 25.82 ms |
| `docx-rust` `0.1.11` | 0.77 / 3.09 / **0.87 ms** | 8.63 / 38.76 / 11.95 ms | — *(`.doc` 미지원)* |
| `docx-rs` `0.4.22` | 1.11 / 5.40 / 1.35 ms | 18.10 / 68.34 / 23.66 ms | — *(`.doc` 미지원)* |

`rwml::extract_text`는 텍스트가 있는 366건 전수에서 `Document::open`과 100%
바이트 동일한 텍스트를 반환합니다. Windows에서 `office_oxide`는 매 호출 16 MiB
스택 스레드를 생성해 소형 파일에 약 0.5–0.9 ms 고정 오버헤드가 붙으므로, 순수
파싱 성능을 공정하게 비교하는 대형 파일 구간(`oo ≥ 5 ms`)을 별도 제시했습니다.
자세한 내용은 [Benchmarks(English)](docs/benchmarks.md)를 참고하세요.

## 아키텍처

```text
 .doc  -- OLE2 / FIB / piece table --\
                                      +--> DocModel --> text / Markdown / HTML
 .docx -- OPC / WordprocessingML ----/            \--> fresh DOCX / PDF preview
        \-- retained package + live XML ----------------> bounded DOCX edits
```

**DOC** 파싱은 복합 파일, FIB, piece table, 코드페이지, 서식 빈, 스타일, 목록,
표, 구역, 필드, 각주·미주, 주석, 이미지를 탐색해 공통 모델을 구성합니다.

**DOCX** 파싱은 OPC 패키지와 WordprocessingML 파트에서 본문, 스타일, 번호 매기기,
관계, 각주·미주, 메모, 머리글·바닥글, 필드, 표, 도형, 변경 이력, 차트 및 지원하는
메타데이터를 읽습니다. 유지된 패키지는 보존 편집에 계속 사용됩니다.

**렌더링**은 모델을 구역, 다단, 문단, 목록, 표, 이미지, 차트, 양방향 텍스트,
폰트 조판, 페이지 배치 단계를 거쳐 PDF로 출력합니다. **쓰기**는 새 모델을 OOXML로
직렬화합니다. 기존 DOCX를 열고 저장할 때는 손실이 있는 공통 모델에서 패키지를 다시
만들지 않고 보존 경로를 사용합니다. 내부 파이프라인과 제한 수치는
[Format internals(English)](docs/format-internals.md)에서 확인할 수 있습니다.

## 문서

| 문서 | 내용 |
|---|---|
| [First success](docs/first-success.md) | Rust, CLI, `rwml-wasm` 5분 첫 실행 가이드 (English) |
| [Compatibility](docs/compatibility.md) | `.doc`/`.docx` 지원 범위, MSRV, 플랫폼, CLI, WASM, PDF 미리보기 한계 (English) |
| [Preservation](docs/preservation.md) | `EditSession` 보존 편집과 `to-docx` 변환 계약 및 제약 (English) |
| [Fields](docs/fields.md) | Word 필드·표 수식 평가 범위, 예산 상한, `UnsupportedFieldEvaluation` 동작 (English) |
| [Format internals](docs/format-internals.md) | OLE2/CFB(`.doc`) 및 OPC/OOXML(`.docx`) 내부 파이프라인과 `DocModel` 구조 (English) |
| [Validation](docs/validation.md) | 테스트, 공개 코퍼스, Render Oracle, WASM, 퍼징 및 릴리스 검증 (English) |
| [Benchmarks](docs/benchmarks.md) | 416건 공개 Word 코퍼스 다중 크레이트 LTO 벤치마크 (오픈률, 패닉, 보존, 속도) (English) |
| [Errors and warnings](docs/errors-and-warnings.md) | `Error`, `ContentWarning` 9종, 불완전 문서 판별 가이드 (English) |
| [WASM response contracts](docs/wasm-response-contracts.md) | `rwml-wasm` 공개 API, 크기·예산 상한, `RwmlErrorObject`, `reportJson` 스키마 (English) |
| [Binary distribution](docs/binary-distribution.md) | 네이티브 바이너리 후보, crates.io·GitHub Release 무결성, npm SLSA provenance, 설치 후 스모크 (English) |
| [npm release](docs/npm-release.md) | `rwml-wasm` 오프라인 빌드, 검증 및 배포 절차 (English) |
| [네이티브 Node 패키지](bindings/node/README.md) | `rwml-native` API, 플랫폼별 미리 빌드된 패키지, 제한 (English) |
| [Node 릴리스](docs/node-release.md) | 플랫폼 패키지, 검증, npm OIDC Trusted Publishing (English) |
| [Python 패키지](bindings/python/README.md) | `rwml_py` API, 오류 종류, 휠·sdist 차이 (English) |
| [Python 릴리스](docs/python-release.md) | 휠 변형, 검증, PyPI OIDC Trusted Publishing (English) |
| [라이브 웹 뷰어](https://hyunjojung.github.io/rwml/) | `rwml-wasm` 기반 100% 브라우저 로컬 `.doc`/`.docx` 뷰어 ([`viewer/README.md`](viewer/README.md)) |
| [ROADMAP.md](ROADMAP.md) | v0.3.0 현황 및 향후 우선순위 (English) |
| [docs.rs](https://docs.rs/rwml/latest/rwml/) | 공개 Rust API 및 기능별 문서 |
| [`examples/`](examples) | 읽기, 쓰기, 변환, 편집, 진단, 렌더링, WASM 예제 |
| [`corpus/public/`](corpus/public) | 라이선스가 명확한 픽스처, 매니페스트, 오라클 및 출처 |
| [CHANGELOG.md](CHANGELOG.md) | 릴리스 이력 및 호환성 변경 사항 |
| [CONTRIBUTING.md](CONTRIBUTING.md) | 공개 기여 절차, 검증 매트릭스, 픽스처 규칙, 릴리스 사전 점검 |
| [Security policy](.github/SECURITY.md) | 비공개 취약점 제보 절차 |

## 기능 및 상태

| Cargo 기능 | 기본값 | 제공 범위 |
|---|:---:|---|
| `docx` | 켜짐 | DOCX 읽기/쓰기, 변환, CLI, 패키지 보존 편집 |
| `render` | 꺼짐 | `parley`와 `krilla` 기반 네이티브 PDF 렌더링; MSRV 1.92 |
| `bundled-fonts` | 꺼짐 | `render` + 한국어·한자, 아랍어, 히브리어 OFL Noto 서브셋 |

의존성이 적은 레거시 DOC 전용 리더가 필요하면 `default-features = false`를
사용하세요.

```toml
rwml = { version = "0.3.0", default-features = false }
```

Rust 1.88에서는 Cargo의 MSRV 인식 리졸버(예: `resolver = "3"` 또는
`CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback`)를 사용하세요. 이 설정이
없으면 Cargo가 Rust 1.89를 요구하는 최신 `uuid`(1.27+, `cfb` 경유) 및
`zip`(9.8+)을 선택합니다. Rust 1.92–1.95에서 `render` 기능을 사용할 때도
`parlance` 0.1.2(`parley` 경유)가 Rust 1.96을 요구하므로 같은 설정이 필요합니다.

### 내장 기능 요약

- **리더:** 문단, 서식 런, 스타일, 목록, 표, 구역, 각주·미주, 메모, 변경 이력,
  필드, 하이퍼링크, 이미지, 차트, 메타데이터 및 원본 형식이 노출하는 진단 정보.
- **필드 처리:** 문서화된 제한 범위 내 결정적 평가. 지원하지 않거나 외부 상태·
  레이아웃에 의존하는 결과는 타입 사유와 함께 캐시 표시 텍스트를 보존합니다.
- **DOCX 작성:** 공개 모델/빌더가 표현하는 서식 텍스트, 목록, 표, 링크, 메모,
  각주·미주, 변경 이력, 필드, 콘텐츠 컨트롤, 이미지, 차트, 구역, 머리글·바닥글,
  메타데이터.
- **내보내기 및 진단:** 텍스트, Markdown, HTML, 이미지 추출, 기계 판독용 기능·
  경고 JSON 리포트.
- **이식성 인터페이스:** 네이티브 라이브러리·CLI, Python용 `rwml-py`, Node.js용
  `rwml-native`, Node.js·브라우저용 `rwml-wasm`, 브라우저 인스펙터 예제.

## 호환성과 한계

`rwml`은 해석된 동작, 보존되는 콘텐츠, 미리보기 근사치를 명확히 구분합니다.

| 영역 | 현재 계약 | 주요 경계 |
|---|---|---|
| 레거시 `.doc` | 읽기, 진단, 내보내기, 변환, 미리보기 | 제자리 편집 및 DOC 쓰기 미지원; Word 6.0/95 및 97–2003 읽기 지원, 암호화 및 Word 2.0 파일 거부 |
| `.docx` 읽기 | 주요 WordprocessingML 표면에 대한 모델과 진단 | 모든 생성기 확장이나 레이아웃 의존 필드를 해석하지는 않음 |
| 새 `.docx` 생성 | 모델 기반 서식 문서 생성 | 지원하는 모델 콘텐츠만 포함하며 원본의 알 수 없는 파트는 미포함 |
| 패키지 보존 편집 | 기능 검사를 거친 집중 편집과 미수정 파트 유지 | 범용 XML/DOM 편집기나 무음 패키지 재생성 없음 |
| PDF | 페이지 기하, 스타일, 목록, 표, 이미지, 차트, 링크 및 제한된 부동 도형 힌트를 지원하는 텍스트 선택 가능 미리보기 | Word와 동일한 페이지 나눔, 일반 부동 개체 리플로우, 완전한 OfficeArt 렌더링은 아님 |
| WASM | 추출, Markdown/HTML, JSON 진단, `.docx` 변환, 패키지 보존 편집 | PDF 렌더링과 번들 폰트 없음; 브라우저 예제는 인스펙터이며 편집 UI가 아님 |

알 수 없는 DOCX 파트는 보존 패키지에 안전하게 유지됩니다. 지원하지 않는 메타파일,
부동 도형, 임베드 개체, 차트 형식, 레이아웃 의존 필드는 진단 경고, 캐시 텍스트,
래스터 폴백 또는 미리보기 자리표시자를 생성할 수 있습니다. Word와 완전히 동일한
레이아웃이나 보관용 PDF 변환에는 Microsoft Word 또는 LibreOffice를 사용하세요.

## 로드맵

작업은 재현 가능한 공개 입력과 집중 회귀 테스트를 기준으로 선정합니다. 자세한
내용은 [ROADMAP.md](ROADMAP.md)를 참고하세요.

- 제한된 DOC/DOCX 파싱과 결정적 필드 평가 심화
- 롤백과 파트 소유권이 명확한 범위에서만 보존 안전 편집 확장
- 모델 기반 PDF 레이아웃, 복합 문자, 표, 이미지, 구역 표현 개선
- 라이선스가 명확한 생성기 픽스처와 성숙 도구 오라클 확대

Word 레이아웃이나 외부 상태가 필요한 값은 사유와 함께 캐시 상태로 유지합니다.
범용 DOM 편집기나 Word 동일 페이지 나눔 보장은 계획하지 않습니다. 실제 문서에서
누락된 사례를 발견하면 최소 공개 파일이나 구조 재현기와 함께
[이슈](https://github.com/HyunjoJung/rwml/issues)를 열어 주세요.

## 기여하기

이슈와 풀 리퀘스트를 환영합니다. [CONTRIBUTING.md](CONTRIBUTING.md)에서 주제별
브랜치 워크플로, 테스트 원칙, 검증 매트릭스, 공개 픽스처 규칙, 릴리스 사전 점검을
확인하세요. 모든 변경은 공개 코드, 테스트, 이슈, PR 맥락만으로 이해할 수 있어야
하며, 비공개 문서나 내부 문서는 절대 업로드하지 마세요.

[행동 강령](.github/CODE_OF_CONDUCT.md)과 [보안 정책](.github/SECURITY.md)도 함께
참고하세요.

### 기여자

`rwml`에 기여해 주신 분들입니다.

- [@zgndia](https://github.com/zgndia)

전체 목록은 [기여자 그래프](https://github.com/HyunjoJung/rwml/graphs/contributors)에서
볼 수 있습니다.

## 라이선스

[MIT 라이선스](LICENSE)로 배포됩니다. 서드파티 의존성 라이선스는
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md)에 정리되어 있습니다. 번들
폰트 서브셋은 [`rwml-fonts/`](rwml-fonts) 아래에 원본 OFL 라이선스와 출처를
유지합니다.

## 상표 고지

`rwml`의 이름은 워드 프로세싱 문서를 위한 ECMA-376 마크업인 WordprocessingML에서
유래했습니다. 이 프로젝트는 독립적인 오픈소스 프로젝트이며 Microsoft와 제휴,
승인 또는 후원 관계가 없습니다. Microsoft, Microsoft Word 및 `.doc`/`.docx` 파일
형식은 Microsoft Corporation의 상표 또는 등록 상표이며 호환성 표시 목적으로만
언급됩니다.

구현은 공개 문서인 [MS-DOC], [MS-CFB], [ECMA-376] 명세를 바탕으로 작성되었으며
Microsoft 소스 코드를 포함하지 않습니다.

[MS-DOC]: https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-doc/
[MS-CFB]: https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-cfb/
[ECMA-376]: https://ecma-international.org/publications-and-standards/standards/ecma-376/
