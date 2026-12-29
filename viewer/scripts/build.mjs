import { createHash } from "node:crypto";
import { copyFile, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const viewerRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repoRoot = resolve(viewerRoot, "..");
const distDir = join(viewerRoot, "dist");

const wasmWebDir = resolve(
  process.env.RWML_WASM_WEB_DIR || join(repoRoot, "target", "wasm-package", "web"),
);

const SAMPLES = [
  {
    id: "kitchen-sink",
    file: "kitchen_sink.docx",
    source: "corpus/public/synthetic/kitchen_sink.docx",
    format: "DOCX",
    title: "Kitchen Sink (DOCX)",
    titleKo: "종합 샘플 (DOCX)",
    description: "Tables, inline PNG image, tracked changes, comments, footnote, text box, and content control.",
    descriptionKo: "표, 인라인 PNG 이미지, 변경 이력, 메모, 각주, 텍스트 상자, 콘텐츠 컨트롤 포함.",
  },
  {
    id: "nested-tables-doc",
    file: "nested_tables.doc",
    source: "corpus/public/benchmark/sample/nested_tables.doc",
    format: "DOC",
    title: "Legacy Nested Tables (DOC)",
    titleKo: "레거시 중첩 표 (DOC)",
    description: "Word 97-2003 binary .doc document with nested tables and read-only package diagnostics.",
    descriptionKo: "중첩 표와 읽기 전용 패키지 진단이 포함된 Word 97-2003 바이너리 .doc 문서.",
  },
  {
    id: "korean-sample-rtf",
    file: "korean_sample.rtf",
    source: "corpus/public/synthetic/korean_sample.rtf",
    format: "RTF",
    title: "Korean Rich Text Sample (RTF)",
    titleKo: "한글 RTF 샘플 문서 (RTF)",
    description: "Synthetic Korean .rtf document with lists, table, hyperlink, and one-click conversion to editable .docx.",
    descriptionKo: "목록, 표, 하이퍼링크가 포함된 합성 한글 .rtf 샘플과 편집용 .docx 원클릭 변환.",
  },
  {
    id: "unsupported-objects",
    file: "unsupported_objects.docx",
    source: "corpus/public/synthetic/unsupported_objects.docx",
    format: "DOCX",
    title: "Diagnostics & Warnings (DOCX)",
    titleKo: "진단 및 경고 샘플 (DOCX)",
    description: "Charts, OLE object, floating shapes, and EMF/WMF metafiles demonstrating structured warnings.",
    descriptionKo: "차트, OLE 개체, 부동 도형, EMF/WMF 메타파일 경고를 보여주는 진단 샘플.",
  },
  {
    id: "fields-docx",
    file: "fields.docx",
    source: "corpus/public/synthetic/fields.docx",
    format: "DOCX",
    title: "Fields & Hyperlinks (DOCX)",
    titleKo: "필드 및 하이퍼링크 (DOCX)",
    description: "Simple and complex Word fields (PAGE, TOC, REF, HYPERLINK, FILENAME, CUSTOM).",
    descriptionKo: "단순·복합 Word 필드(PAGE, TOC, REF, HYPERLINK, FILENAME, CUSTOM) 진단.",
  },
];

const SRC_FILES = [
  "styles.css",
  "preview.css",
  "i18n.mjs",
  "format.mjs",
  "worker.mjs",
  "main.mjs",
];

function sha256(buffer) {
  return createHash("sha256").update(buffer).digest("hex");
}

async function copyChecked(from, to) {
  await mkdir(dirname(to), { recursive: true });
  await copyFile(from, to);
}

async function build() {
  await rm(distDir, { recursive: true, force: true });
  await mkdir(distDir, { recursive: true });

  await copyChecked(join(viewerRoot, "index.html"), join(distDir, "index.html"));
  for (const name of SRC_FILES) {
    await copyChecked(join(viewerRoot, "src", name), join(distDir, "src", name));
  }

  const runtimeDir = join(distDir, "runtime", "rwml-wasm");
  await mkdir(runtimeDir, { recursive: true });
  const wasmArtifacts = {};
  for (const asset of ["rwml_wasm.js", "rwml_wasm_bg.wasm"]) {
    const srcPath = join(wasmWebDir, asset);
    const destPath = join(runtimeDir, asset);
    const bytes = await readFile(srcPath);
    if (asset.endsWith(".wasm") && bytes.subarray(0, 4).toString("binary") !== "\0asm") {
      throw new Error(`Invalid WebAssembly binary: ${srcPath}`);
    }
    await writeFile(destPath, bytes);
    wasmArtifacts[asset] = {
      bytes: bytes.length,
      sha256: sha256(bytes),
    };
  }
  await writeFile(
    join(runtimeDir, "integrity.json"),
    `${JSON.stringify({ runtime: "rwml-wasm", files: wasmArtifacts }, null, 2)}\n`,
  );

  const samplesDir = join(distDir, "samples");
  await mkdir(samplesDir, { recursive: true });
  const manifestSamples = [];
  for (const sample of SAMPLES) {
    const srcPath = join(repoRoot, sample.source);
    const destPath = join(samplesDir, sample.file);
    const bytes = await readFile(srcPath);
    await writeFile(destPath, bytes);
    manifestSamples.push({
      id: sample.id,
      file: sample.file,
      format: sample.format,
      title: sample.title,
      titleKo: sample.titleKo,
      description: sample.description,
      descriptionKo: sample.descriptionKo,
      bytes: bytes.length,
      sha256: sha256(bytes),
    });
  }
  await writeFile(
    join(samplesDir, "manifest.json"),
    `${JSON.stringify({ samples: manifestSamples }, null, 2)}\n`,
  );

  await copyChecked(join(repoRoot, "LICENSE"), join(distDir, "LICENSE.txt"));
  await copyChecked(
    join(repoRoot, "bindings", "wasm", "THIRD_PARTY_NOTICES.txt"),
    join(distDir, "THIRD_PARTY_NOTICES.txt"),
  );
  // Prevent GitHub Pages Jekyll processing so relative assets are served verbatim.
  await writeFile(join(distDir, ".nojekyll"), "");

  console.log(
    JSON.stringify(
      {
        distDir: "viewer/dist",
        wasmSha256: wasmArtifacts["rwml_wasm_bg.wasm"].sha256,
        wasmBytes: wasmArtifacts["rwml_wasm_bg.wasm"].bytes,
        samples: manifestSamples.length,
      },
      null,
      2,
    ),
  );
}

await build();
