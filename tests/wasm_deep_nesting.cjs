// Synthetic hostile documents shared by the WASM smoke, Node, and browser tests.
// A trap would poison the module for every later call, so each caller must also
// read an ordinary document afterwards.
const crcTable = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let bit = 0; bit < 8; bit++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});
function crc32(bytes) {
  let c = 0xffffffff;
  for (const byte of bytes) c = crcTable[(c ^ byte) & 255] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

/** Build a stored (uncompressed) ZIP from [name, text] pairs. */
function storedZip(files) {
  const local = [], central = [];
  let offset = 0;
  for (const [name, text] of files) {
    const path = Buffer.from(name), data = Buffer.from(text);
    const common = Buffer.alloc(26);
    common.writeUInt16LE(20, 0);
    common.writeUInt16LE(0x21, 8);
    common.writeUInt32LE(crc32(data), 10);
    common.writeUInt32LE(data.length, 14);
    common.writeUInt32LE(data.length, 18);
    common.writeUInt16LE(path.length, 22);
    const tail = Buffer.alloc(14);
    tail.writeUInt32LE(offset, 10);
    local.push(Buffer.from("PK\x03\x04", "latin1"), common, path, data);
    central.push(Buffer.from("PK\x01\x02\x14\x00", "latin1"), common, tail, path);
    offset += 30 + path.length + data.length;
  }
  const directory = Buffer.concat(central), end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(files.length, 8);
  end.writeUInt16LE(files.length, 10);
  end.writeUInt32LE(directory.length, 12);
  end.writeUInt32LE(offset, 16);
  return new Uint8Array(Buffer.concat([...local, directory, end]));
}

function docx(body, extra = []) {
  return storedZip([
    ["[Content_Types].xml", '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>'],
    ["_rels/.rels", '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>'],
    ["word/document.xml", `<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>${body}</w:body></w:document>`],
    ...extra,
  ]);
}

const run = "<w:r><w:t>deep</w:t></w:r>", paragraph = `<w:p>${run}</w:p>`;
const nest = (open, close, depth, inner) => open.repeat(depth) + inner + close.repeat(depth);
const xmlLimit = "word/document.xml: XML nesting exceeds 512 elements";

/** Documents that must throw a structured error with exactly this cause. */
exports.rejected = [
  ["2,000 nested tables", docx(nest("<w:tbl><w:tr><w:tc>", "</w:tc></w:tr></w:tbl>", 2000, paragraph)), xmlLimit],
  ["50,000 nested content controls", docx(nest("<w:sdt><w:sdtContent>", "</w:sdtContent></w:sdt>", 50000, paragraph)), xmlLimit],
  ["20,000 nested fields", docx(`<w:p>${nest('<w:fldSimple w:instr="ZZZ">', "</w:fldSimple>", 20000, run)}</w:p>`), xmlLimit],
];

const field = (instruction) => docx(`<w:p><w:fldSimple w:instr="${instruction}">${run}</w:fldSimple></w:p>`);
const tables = (depth) => docx(nest("<w:tbl><w:tr><w:tc>", "</w:tc></w:tr></w:tbl>", depth, paragraph));

/** Documents that must read as "deep": the deepest allowed tables, and field
 * expressions nested too deep to evaluate, so their cached result is kept. */
exports.accepted = [
  ["64 nested tables", tables(64)],
  ["50,000 nested parentheses", field(`= ${nest("(", ")", 50000, "1")}`)],
  ["20,000 nested EQ lists", field(`EQ ${nest("\\l(", ")", 20000, "1")}`)],
  ["20,000 nested EQ lists with an escaped parenthesis", field(`EQ ${nest("\\l(\\),", ")", 20000, "1")}`)],
  ["20,000 nested EQ lists with a quoted parenthesis", field(`EQ ${nest("\\l(&quot;)&quot;,", ")", 20000, "1")}`)],
];

const after = paragraph.replace("deep", "after");
const deepTables = nest("<w:tbl><w:tr><w:tc>", "</w:tc></w:tr></w:tbl>", 2000, paragraph);
const story = (name, root, open = "", close = "", type = root) => docx(
  `<w:p><w:pPr><w:sectPr><w:${type}Reference xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" w:type="default" r:id="rId1"/></w:sectPr></w:pPr></w:p>${after}`,
  [
    ["word/_rels/document.xml.rels", `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/${type}" Target="${name}"/></Relationships>`],
    [`word/${name}`, `<w:${root} xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">${open}${deepTables}${close}</w:${root}>`],
  ]);

/** Documents that open without some content and read as "after"; `reportJson` must
 * hold a warning with these fields. */
const unreadable = (part) => ({ kind: "UnreadablePart", part: `word/${part}`, reason: "XML nesting exceeds 512 elements" });
exports.partial = [
  ["65 nested tables", docx(nest("<w:tbl><w:tr><w:tc>", "</w:tc></w:tr></w:tbl>", 65, paragraph) + after),
    { kind: "TooDeepPart", part: "word/document.xml" }],
  ["over-deep header", story("header1.xml", "hdr", "", "", "header"), unreadable("header1.xml")],
  ["over-deep footer", story("footer1.xml", "ftr", "", "", "footer"), unreadable("footer1.xml")],
  ["over-deep footnotes", story("footnotes.xml", "footnotes", '<w:footnote w:id="1">', "</w:footnote>"), unreadable("footnotes.xml")],
  ["over-deep endnotes", story("endnotes.xml", "endnotes", '<w:endnote w:id="1">', "</w:endnote>"), unreadable("endnotes.xml")],
  ["over-deep comments", story("comments.xml", "comments", '<w:comment w:id="1">', "</w:comment>"), unreadable("comments.xml")],
];
