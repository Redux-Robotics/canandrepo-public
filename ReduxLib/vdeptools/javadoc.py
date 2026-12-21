"""
Extracts code snippets from Javadoc HTML into a target directory so Gradle can compile them.
Uses only the Python standard library (no bs4/lxml required).
"""

import dataclasses
import html.parser
import shutil
import sys
import textwrap
from pathlib import Path


@dataclasses.dataclass
class ClassName:
    package: str
    name: str

    @classmethod
    def from_fname(cls, fname: str):
        spl_fname = fname[: -len(".html")].split("/")
        return cls(".".join(spl_fname[:-1]), spl_fname[-1])

    @property
    def fqcn(self) -> str:
        return self.package + "." + self.name


@dataclasses.dataclass
class PreBlock:
    entry_id: str
    classes: list[str]
    text: str


class _AllClassesParser(html.parser.HTMLParser):
    """Finds all class page hrefs inside <div id="all-classes-table"> -> col-first divs."""

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.table_depth = 0
        self.col_depth = 0
        self.pages: set[str] = set()

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]):
        attr_map = dict(attrs)
        classes = (attr_map.get("class") or "").split()
        if tag == "div":
            if self.table_depth > 0:
                self.table_depth += 1
            elif attr_map.get("id") == "all-classes-table":
                self.table_depth = 1

            if self.col_depth > 0:
                self.col_depth += 1
            elif self.table_depth > 0 and "col-first" in classes:
                self.col_depth = 1
        elif tag == "a" and self.col_depth > 0:
            href = attr_map.get("href")
            if href and href.endswith(".html"):
                self.pages.add(href)

    def handle_endtag(self, tag: str):
        if tag == "div":
            if self.col_depth > 0:
                self.col_depth -= 1
            if self.table_depth > 0:
                self.table_depth -= 1


class _ClassPageParser(html.parser.HTMLParser):
    """Extracts <pre> blocks inside class-description, constructor-detail, and method-detail."""

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self._section_stack: list[tuple[str, list[str]]] = []
        self._in_pre = False
        self._pre_classes: list[str] = []
        self._pre_buf: list[str] = []
        self.blocks: list[PreBlock] = []

    def _current_entry_id(self) -> str | None:
        # Check innermost relevant section
        for sec_id, sec_classes in reversed(self._section_stack):
            if "detail" in sec_classes and sec_id:
                # Only if inside constructor-detail or method-detail
                if any(
                    parent_id in ("constructor-detail", "method-detail")
                    for parent_id, _ in self._section_stack
                ):
                    return sec_id
            if sec_id == "class-description":
                return "<class>"
        return None

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]):
        attr_map = dict(attrs)
        classes = (attr_map.get("class") or "").split()
        if tag == "section":
            self._section_stack.append((attr_map.get("id") or "", classes))
        elif tag == "pre" and self._current_entry_id() is not None:
            self._in_pre = True
            self._pre_classes = list(classes)
            self._pre_buf = []
        elif tag == "code" and self._in_pre:
            self._pre_classes.extend(classes)

    def handle_endtag(self, tag: str):
        if tag == "pre" and self._in_pre:
            entry_id = self._current_entry_id()
            if entry_id is not None:
                self.blocks.append(PreBlock(entry_id, self._pre_classes, "".join(self._pre_buf)))
            self._in_pre = False
            self._pre_classes = []
            self._pre_buf = []
        elif tag == "section" and self._section_stack:
            self._section_stack.pop()

    def handle_data(self, data: str):
        if self._in_pre:
            self._pre_buf.append(data)


def sanitize_name(s: str) -> str:
    v = []
    for c in s:
        if c.isalnum() or c in "$_":
            v.append(c)
        elif c == ".":
            v.append("_1")
        else:
            v.append("_")
    return "".join(v)


def fetch_class_pages(jdoc_root: Path) -> list[str]:
    """Extracts a list of class pages from the javadoc class index."""
    parser = _AllClassesParser()
    parser.feed((jdoc_root / "allclasses-index.html").read_text(encoding="utf-8"))
    return sorted(parser.pages)


def generate_source_file(jdoc_root: Path, page: str) -> tuple[str | None, str | None]:
    """
    Generates source files from <pre> tags.

    Directives may be added to the <pre> tags' class= attribute.
    For example, to exclude a <pre> tag from code, use the not-code class.

    To include additional java packages, use something like:
    <pre class="include-com_reduxrobotics_frames_FrameData"> [code here] </pre>

    Trailing underscores imply a wildcard import:
    <pre class="include-com_reduxrobotics_frames_"> [code here] </pre>
    """
    cname = ClassName.from_fname(page)
    parser = _ClassPageParser()
    parser.feed((jdoc_root / page).read_text(encoding="utf-8"))

    snippets: list[str] = []
    imports = {f"import {cname.package}.*;"}
    snippet_class = sanitize_name(cname.name)

    counts: dict[str, int] = {}
    for block in parser.blocks:
        if any(c in ("not-code", "language-text", "language-not-code") for c in block.classes):
            continue

        for attr in block.classes:
            if attr.startswith("include-"):
                ipt = attr[len("include-") :].replace("_", ".")
                if ipt.endswith("."):
                    imports.add(f"import {ipt}*;")
                else:
                    imports.add(f"import {ipt};")

        idx = counts.get(block.entry_id, 0)
        counts[block.entry_id] = idx + 1

        snippets.append(
            f"""
    /** From {snippet_class} */
    public static void {sanitize_name(snippet_class + "_" + block.entry_id)}_{idx}() {{
{textwrap.indent(block.text, " " * 8)}
    }}"""
        )

    if not snippets:
        return None, None

    newline = "\n"
    return f"{snippet_class}Snippets", f"""package snippets;
{newline.join(sorted(imports))}

class {snippet_class}Snippets {{
{newline.join(snippets)}
}}
"""


def main(jdoc_root: Path, output_root: Path):
    pages = fetch_class_pages(jdoc_root)

    snippets_root = output_root / "snippets"
    shutil.rmtree(output_root, ignore_errors=True)
    snippets_root.mkdir(parents=True, exist_ok=True)

    count = 0
    for pg in pages:
        name, src = generate_source_file(jdoc_root, pg)
        if not name or not src:
            continue
        (snippets_root / f"{name}.java").write_text(src, encoding="utf-8")
        count += 1

    print(f"Generated {count} Java snippet file(s) in {snippets_root}")


if __name__ == "__main__":
    if len(sys.argv) < 3:
        print(f"Usage: {sys.argv[0]} <javadoc_html_dir> <output_java_src_dir>", file=sys.stderr)
        sys.exit(2)
    main(Path(sys.argv[1]), Path(sys.argv[2]))
