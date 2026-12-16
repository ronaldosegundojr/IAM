# -*- coding: utf-8 -*-
"""Gerador de documentos Word do IAM (ferramenta create_docx).

Mesmo padrão das apresentações: base neutra com 1 ou 2 cores de marca, capa com
título que diz a conclusão, títulos numerados opcionais, caixas "O QUE ISSO DIZ"
com barra lateral, tabelas com cabeçalho escuro e variações coloridas, linha de
números grandes, rodapé com fonte e página, números no formato brasileiro.

Uso: python iam_docx.py spec.json saida.docx
"""
import json
import re
import sys

from docx import Document
from docx.enum.section import WD_ORIENT
from docx.enum.table import WD_TABLE_ALIGNMENT, WD_CELL_VERTICAL_ALIGNMENT
from docx.enum.text import WD_ALIGN_PARAGRAPH, WD_BREAK, WD_TAB_ALIGNMENT
from docx.oxml import OxmlElement
from docx.oxml.ns import qn
from docx.shared import Cm, Pt, RGBColor

PALETTES = {
    "analytics": dict(a="1554E8", b="C8102E", c="B98A12", dark="111827"),
    "vermelho": dict(a="C8102E", b="111827", c="6B7280", dark="111111"),
    "oceano": dict(a="1F4E79", b="00A3A3", c="F2A541", dark="0F2A43"),
    "floresta": dict(a="2C5F2D", b="D9822B", c="97BC62", dark="1B2A1F"),
    "esmeralda": dict(a="0B6E4F", b="F4B942", c="1F4E79", dark="073B2A"),
    "grafite": dict(a="2B2D42", b="D90429", c="8D99AE", dark="1F2029"),
    "corporativo": dict(a="1D3557", b="E76F51", c="2A9D8F", dark="14213D"),
    "terra": dict(a="B85042", b="4A6C6F", c="E9A23B", dark="3B2418"),
    "violeta": dict(a="5E548E", b="F2A65A", c="BE95C4", dark="231942"),
    "vinho": dict(a="6D2E46", b="D4A373", c="2F3C7E", dark="2E1520"),
    "mono": dict(a="222222", b="C0392B", c="6F6F6F", dark="111111"),
}
INK, INK2, LINE = "1A1F2B", "5B6475", "DCE2EC"
POS, NEG = "0E8A4F", "C62828"
warnings = []


def mix(h1, h2, t):
    a = [int(h1[i:i + 2], 16) for i in (0, 2, 4)]
    b = [int(h2[i:i + 2], 16) for i in (0, 2, 4)]
    return "".join(f"{round(x + (y - x) * t):02X}" for x, y in zip(a, b))


def tint(h, t):
    return mix(h, "FFFFFF", t)


def _br(s):
    return s.replace(",", "X").replace(".", ",").replace("X", ".")


def fmt(v, kind="decimal", cur="R$", dec=None):
    if v is None or v == "":
        return ""
    if isinstance(v, str):
        return v
    if kind == "percent":
        x = v * 100 if abs(v) <= 1.5 else v
        if dec is None:
            dec = 1 if abs(round(x, 1) - x) < 0.005 else 2
        return _br(f"{x:,.{dec}f}") + "%"
    if kind == "currency":
        d = dec if dec is not None else (0 if float(v).is_integer() and abs(v) >= 1000 else 2)
        return cur + " " + _br(f"{v:,.{d}f}")
    if kind == "integer":
        return _br(f"{round(v):,}")
    d = dec if dec is not None else (0 if float(v).is_integer() else 2)
    return _br(f"{v:,.{d}f}")


def fmt_delta(v, kind="percent"):
    if v is None or v == "":
        return "", 0
    if isinstance(v, str):
        s = v.strip()
        return s, (-1 if s.startswith(("-", "−")) else 1 if s.startswith("+") else 0)
    sign = 1 if v > 0 else (-1 if v < 0 else 0)
    return ("+" if sign > 0 else "−" if sign < 0 else "") + fmt(abs(v), kind), sign


TOKEN = re.compile(r"(\*\*.+?\*\*|==.+?==|\{[+\-−].+?\}|_.+?_)")


def shade(cell_or_par, fill, is_par=False):
    el = cell_or_par._p if is_par else cell_or_par._tc
    pr = el.get_or_add_pPr() if is_par else el.get_or_add_tcPr()
    shd = OxmlElement("w:shd")
    shd.set(qn("w:val"), "clear")
    shd.set(qn("w:color"), "auto")
    shd.set(qn("w:fill"), fill)
    pr.append(shd)


def borders(cell, color=LINE, sz=4, sides=("top", "left", "bottom", "right")):
    tcPr = cell._tc.get_or_add_tcPr()
    b = tcPr.find(qn("w:tcBorders"))
    if b is None:
        b = OxmlElement("w:tcBorders")
        tcPr.append(b)
    for side in ("top", "left", "bottom", "right"):
        e = OxmlElement(f"w:{side}")
        if side in sides:
            e.set(qn("w:val"), "single")
            e.set(qn("w:sz"), str(sz))
            e.set(qn("w:color"), color)
        else:
            e.set(qn("w:val"), "nil")
        b.append(e)


def cell_margins(cell, top=80, bottom=80, left=140, right=140):
    tcPr = cell._tc.get_or_add_tcPr()
    m = OxmlElement("w:tcMar")
    for k, v in (("top", top), ("bottom", bottom), ("start", left), ("end", right)):
        e = OxmlElement(f"w:{k}")
        e.set(qn("w:w"), str(v))
        e.set(qn("w:type"), "dxa")
        m.append(e)
    tcPr.append(m)


def para_border_left(p, color, sz=24, space=10):
    pPr = p._p.get_or_add_pPr()
    bd = OxmlElement("w:pBdr")
    e = OxmlElement("w:left")
    e.set(qn("w:val"), "single")
    e.set(qn("w:sz"), str(sz))
    e.set(qn("w:space"), str(space))
    e.set(qn("w:color"), color)
    bd.append(e)
    pPr.append(bd)


def set_widths(t, widths_cm):
    """Larguras fixas de coluna (Word e LibreOffice respeitam tblGrid + tcW + layout fixo)."""
    t.autofit = False
    tblPr = t._tbl.tblPr
    lay = OxmlElement("w:tblLayout")
    lay.set(qn("w:type"), "fixed")
    tblPr.append(lay)
    grid = t._tbl.tblGrid
    for gc, wcm in zip(grid.findall(qn("w:gridCol")), widths_cm):
        gc.set(qn("w:w"), str(int(wcm * 567)))
    for j, wcm in enumerate(widths_cm):
        t.columns[j].width = Cm(wcm)
        for cell in t.columns[j].cells:
            cell.width = Cm(wcm)


def keep_with_next(p):
    p.paragraph_format.keep_with_next = True


class Doc:
    def __init__(self, spec):
        self.spec = spec
        pal = str(spec.get("palette", "analytics")).lower()
        if pal not in PALETTES:
            warnings.append(f"paleta '{pal}' não existe; usei analytics")
            pal = "analytics"
        self.c = dict(PALETTES[pal])
        for k, v in (spec.get("colors") or {}).items():
            if k in self.c and re.fullmatch(r"[0-9A-Fa-f]{6}", str(v).lstrip("#")):
                self.c[k] = str(v).lstrip("#").upper()
        f = spec.get("fonts") or {}
        self.head, self.body = f.get("head", "Arial"), f.get("body", "Arial")
        self.cur = spec.get("currency", "R$")
        self.d = Document()
        sec = self.d.sections[0]
        if spec.get("landscape"):
            sec.orientation = WD_ORIENT.LANDSCAPE
            sec.page_width, sec.page_height = sec.page_height, sec.page_width
        sec.left_margin = sec.right_margin = Cm(2.5)
        sec.top_margin, sec.bottom_margin = Cm(2.4), Cm(2.2)
        self.width_cm = (sec.page_width - sec.left_margin - sec.right_margin) / 360000
        st = self.d.styles["Normal"]
        st.font.name, st.font.size = self.body, Pt(10.5)
        st.font.color.rgb = RGBColor.from_string("2B3140")
        st.element.rPr.rFonts.set(qn("w:eastAsia"), self.body)
        st.paragraph_format.space_after = Pt(8)
        st.paragraph_format.line_spacing = 1.35
        for lvl, size, col in ((1, 20, self.c["dark"]), (2, 14, self.c["dark"]), (3, 12, INK)):
            hs = self.d.styles[f"Heading {lvl}"]
            hs.font.name, hs.font.size, hs.font.bold = self.head, Pt(size), True
            hs.font.color.rgb = RGBColor.from_string(col)
            rpr = hs.element.get_or_add_rPr()
            rf = rpr.find(qn("w:rFonts"))
            if rf is None:
                rf = OxmlElement("w:rFonts")
                rpr.append(rf)
            for k in ("w:asciiTheme", "w:hAnsiTheme", "w:eastAsiaTheme", "w:cstheme"):
                if rf.get(qn(k)) is not None:
                    del rf.attrib[qn(k)]
            for k in ("w:ascii", "w:hAnsi", "w:eastAsia", "w:cs"):
                rf.set(qn(k), self.head)
            hs.paragraph_format.space_before = Pt(26 if lvl == 1 else 16)
            hs.paragraph_format.space_after = Pt(8 if lvl == 1 else 4)
            hs.paragraph_format.keep_with_next = True
        self.footer()
        cp = self.d.core_properties
        cp.title, cp.author = spec.get("title", ""), spec.get("author", "IAM")
        self.hn = [0, 0]

    def runs(self, p, text, size=None, color=None, bold=False, italic=False, font=None):
        for part in TOKEN.split(str(text)):
            if not part:
                continue
            b, it, col = bold, italic, color
            if part.startswith("**") and part.endswith("**"):
                part, b = part[2:-2], True
            elif part.startswith("==") and part.endswith("=="):
                part, b, col = part[2:-2], True, self.c["a"]
            elif part.startswith("{") and part.endswith("}"):
                part = part[1:-1]
                b, col = True, (POS if part[0] == "+" else NEG)
                if part[0] == "-":
                    part = "−" + part[1:]
            elif part.startswith("_") and part.endswith("_") and len(part) > 2:
                part, it = part[1:-1], True
            r = p.add_run(part)
            r.bold, r.italic = b, it
            if size:
                r.font.size = Pt(size)
            if col:
                r.font.color.rgb = RGBColor.from_string(col)
            if font:
                r.font.name = font
        return p

    def footer(self):
        sec = self.d.sections[0]
        txt = self.spec.get("footer", "")
        p = sec.footer.paragraphs[0]
        ts = p.paragraph_format.tab_stops
        for pos in (4680, 9360):  # tabulações do estilo Footer (centro e direita em polegadas fixas)
            ts.add_tab_stop(pos * 635, WD_TAB_ALIGNMENT.CLEAR)
        ts.add_tab_stop(Cm(self.width_cm), WD_TAB_ALIGNMENT.RIGHT)
        r = p.add_run(txt)
        r.font.size, r.font.color.rgb = Pt(8.5), RGBColor.from_string("9AA3B2")
        p.add_run("\t")
        for kind in ("begin", None, "end"):
            if kind == "begin":
                f = OxmlElement("w:fldChar")
                f.set(qn("w:fldCharType"), "begin")
                rr = p.add_run()
                rr._r.append(f)
            elif kind is None:
                it = OxmlElement("w:instrText")
                it.set(qn("xml:space"), "preserve")
                it.text = "PAGE"
                rr = p.add_run()
                rr._r.append(it)
            else:
                f = OxmlElement("w:fldChar")
                f.set(qn("w:fldCharType"), "end")
                rr = p.add_run()
                rr._r.append(f)
            rr.font.size, rr.font.color.rgb = Pt(8.5), RGBColor.from_string("9AA3B2")
        if self.spec.get("brand", {}).get("name"):
            hp = sec.header.paragraphs[0]
            hp.alignment = WD_ALIGN_PARAGRAPH.RIGHT
            r = hp.add_run(self.spec["brand"]["name"])
            r.bold, r.font.size = True, Pt(10)
            if self.spec["brand"].get("tagline"):
                r2 = hp.add_run("  " + self.spec["brand"]["tagline"])
                r2.font.size, r2.font.color.rgb = Pt(8), RGBColor.from_string(INK2)
        if self.spec.get("classification"):
            hp = sec.header.add_paragraph()
            r = hp.add_run(self.spec["classification"])
            r.font.size, r.font.color.rgb = Pt(8), RGBColor.from_string("9AA3B2")

    # ---------- blocos ----------
    def cover(self, b):
        """Capa em página própria: muito respiro, título grande, metadados no pé da página."""
        for _ in range(5):
            sp = self.d.add_paragraph()
            sp.paragraph_format.space_after = Pt(10)
        if b.get("kicker"):
            p = self.d.add_paragraph()
            p.paragraph_format.space_after = Pt(10)
            self.runs(p, b["kicker"].upper(), size=10, bold=True, color=self.c["b"])
            self.spacing(p, 40)
        p = self.d.add_paragraph()
        p.paragraph_format.space_after = Pt(14)
        p.paragraph_format.line_spacing = 1.05
        self.runs(p, b.get("title", ""), size=30, bold=True, color=self.c["dark"], font=self.head)
        if b.get("subtitle"):
            p = self.d.add_paragraph()
            p.paragraph_format.line_spacing = 1.3
            self.runs(p, b["subtitle"], size=13.5, color=INK2)
        for _ in range(9):
            self.d.add_paragraph().paragraph_format.space_after = Pt(10)
        meta = b.get("meta_items") or ([{"label": "Base", "text": b["meta"]}] if b.get("meta") else [])
        if meta:
            t = self.d.add_table(rows=1, cols=len(meta))
            set_widths(t, [self.width_cm / len(meta)] * len(meta))
            for i, m in enumerate(meta):
                cell = t.cell(0, i)
                borders(cell, LINE, 6, ("top",))
                cell_margins(cell, 120, 60, 0, 200)
                p = cell.paragraphs[0]
                self.runs(p, str(m.get("label", "")).upper(), size=8, bold=True, color=INK2)
                self.spacing(p, 20)
                p2 = cell.add_paragraph()
                self.runs(p2, m.get("text", ""), size=10, color=INK)
        self.d.add_paragraph().add_run().add_break(WD_BREAK.PAGE)

    def spacing(self, p, val):
        """Espaçamento entre letras (rótulos em maiúsculas respiram melhor)."""
        for r in p.runs:
            rpr = r._r.get_or_add_rPr()
            sp = OxmlElement("w:spacing")
            sp.set(qn("w:val"), str(val))
            rpr.append(sp)

    def heading(self, b, lvl):
        txt = b.get("text", b.get("title", ""))
        if self.spec.get("numbered") and lvl <= 2:
            if lvl == 1:
                self.hn = [self.hn[0] + 1, 0]
                txt = f"{self.hn[0]}. {txt}"
            else:
                self.hn[1] += 1
                txt = f"{self.hn[0]}.{self.hn[1]} {txt}"
        if b.get("eyebrow"):
            ep = self.d.add_paragraph()
            ep.paragraph_format.space_before = Pt(14)
            ep.paragraph_format.space_after = Pt(0)
            keep_with_next(ep)
            self.runs(ep, b["eyebrow"].upper(), size=8.5, bold=True, color=self.c["b"])
            self.spacing(ep, 30)
        h = self.d.add_heading(level=lvl)
        if b.get("eyebrow"):
            h.paragraph_format.space_before = Pt(2)
        self.runs(h, txt, size={1: 20, 2: 14, 3: 12}[lvl], bold=True, font=self.head,
                  color={1: self.c["dark"], 2: self.c["dark"], 3: INK}[lvl])
        if b.get("subtitle"):
            sp = self.d.add_paragraph()
            self.runs(sp, b["subtitle"], size=10.5, color=INK2)
        return h

    def paragraph(self, b):
        p = self.d.add_paragraph()
        self.runs(p, b.get("text", ""))
        return p

    def lista(self, b, numbered=False):
        style = "List Number" if numbered else "List Bullet"
        for it in b.get("items", []):
            p = self.d.add_paragraph(style=style)
            p.paragraph_format.space_after = Pt(3)
            self.runs(p, it)

    def callout(self, b):
        """Caixa 'O QUE ISSO DIZ': fundo claro e barra lateral colorida."""
        col = {"a": self.c["a"], "b": self.c["b"]}.get(b.get("color", "b"), self.c["b"])
        t = self.d.add_table(rows=1, cols=1)
        set_widths(t, [self.width_cm])
        cell = t.cell(0, 0)
        shade(cell, "F6F8FB")
        borders(cell, LINE, 4, ())
        tcb = cell._tc.get_or_add_tcPr().find(qn("w:tcBorders"))
        for e in tcb:
            if e.tag == qn("w:left"):
                e.set(qn("w:val"), "single")
                e.set(qn("w:sz"), "24")
                e.set(qn("w:color"), col)
        cell_margins(cell, 200, 200, 300, 300)
        p = cell.paragraphs[0]
        if b.get("label", "O que isso diz"):
            p.paragraph_format.space_after = Pt(4)
            self.runs(p, b.get("label", "O que isso diz").upper(), size=8.5, bold=True, color=col)
            self.spacing(p, 30)
            p = cell.add_paragraph()
        p.paragraph_format.space_after = Pt(0)
        self.runs(p, b.get("text", ""), size=10.5)
        self.d.add_paragraph().paragraph_format.space_after = Pt(2)

    def kpis(self, b):
        items = b.get("items", [])[:4]
        if not items:
            return
        n = len(items)
        # colunas de cartão intercaladas com colunas finas vazias = espaço entre os cartões
        t = self.d.add_table(rows=1, cols=n * 2 - 1)
        t.alignment = WD_TABLE_ALIGNMENT.CENTER
        gap = 0.35
        cwid = (self.width_cm - gap * (n - 1)) / n
        set_widths(t, [cwid if j % 2 == 0 else gap for j in range(n * 2 - 1)])
        for j in range(1, n * 2 - 1, 2):
            borders(t.cell(0, j), sides=())
        for i, it in enumerate(items):
            cell = t.cell(0, i * 2)
            hi = it.get("highlight")
            shade(cell, tint(self.c["b"], 0.92) if hi else "F3F6FA")
            borders(cell, self.c["b"], 8, ("top",)) if hi else borders(cell, sides=())
            cell_margins(cell, 220, 200, 220, 160)
            p = cell.paragraphs[0]
            p.paragraph_format.space_after = Pt(6)
            self.runs(p, str(it.get("label", "")).upper(), size=7.5, bold=True, color=INK2)
            self.spacing(p, 20)
            p = cell.add_paragraph()
            p.paragraph_format.space_after = Pt(4)
            p.paragraph_format.line_spacing = 1.0
            self.runs(p, fmt(it.get("value"), it.get("format"), self.cur, it.get("dec")), size=20 if n <= 3 else 17, bold=True, color=self.c["dark"])
            p = cell.add_paragraph()
            p.paragraph_format.space_after = Pt(0)
            if it.get("delta") is not None:
                txt, sign = fmt_delta(it["delta"], it.get("delta_format", "percent"))
                good = (sign > 0) if it.get("good", "up") == "up" else (sign < 0)
                r = p.add_run(("▼ " if sign < 0 else "▲ ") + txt.lstrip("+−"))
                r.bold, r.font.size = True, Pt(8.5)
                r.font.color.rgb = RGBColor.from_string(INK2 if sign == 0 else (POS if good else NEG))
                if it.get("compare"):
                    r2 = p.add_run("  " + it["compare"])
                    r2.font.size, r2.font.color.rgb = Pt(8), RGBColor.from_string(INK2)
            elif it.get("note"):
                self.runs(p, it["note"], size=8.5, color=INK2)
        sp = self.d.add_paragraph()
        sp.paragraph_format.space_after = Pt(4)

    def table(self, b):
        cols = [c if isinstance(c, dict) else {"header": str(c)} for c in b.get("columns", [])]
        rows = b.get("rows", [])
        if b.get("caption"):
            p = self.d.add_paragraph()
            self.runs(p, b["caption"], size=9.5, bold=True, color=INK2)
            keep_with_next(p)
        t = self.d.add_table(rows=1 + len(rows) + (1 if b.get("total") else 0), cols=len(cols))
        t.alignment = WD_TABLE_ALIGNMENT.CENTER
        kinds = [c.get("format", "text") for c in cols]
        wts = [c.get("width", 2.0 if k == "text" else 2.6 if k == "comment" else 1.25) for c, k in zip(cols, kinds)]
        set_widths(t, [self.width_cm * w / sum(wts) for w in wts])

        def put(i, j, parts, fill, align):
            cell = t.cell(i, j)
            shade(cell, fill)
            borders(cell, "FFFFFF" if i == 0 else "E6EAF0", 4, ("bottom",))
            cell_margins(cell, 110, 110, 120, 120)
            cell.vertical_alignment = WD_CELL_VERTICAL_ALIGNMENT.CENTER
            p = cell.paragraphs[0]
            p.paragraph_format.space_after = Pt(0)
            p.alignment = align
            for txt, o in parts:
                r = p.add_run(txt)
                r.bold, r.italic = o.get("bold", False), o.get("italic", False)
                r.font.size = Pt(o.get("size", 9.5))
                r.font.color.rgb = RGBColor.from_string(o.get("color", INK))

        L, R, C_ = WD_ALIGN_PARAGRAPH.LEFT, WD_ALIGN_PARAGRAPH.RIGHT, WD_ALIGN_PARAGRAPH.CENTER
        # cabeçalho repete em cada página e linhas não se partem
        for ri, row in enumerate(t.rows):
            trPr = row._tr.get_or_add_trPr()
            cs = OxmlElement("w:cantSplit")
            trPr.append(cs)
            if ri == 0:
                th = OxmlElement("w:tblHeader")
                trPr.append(th)
        for j, c in enumerate(cols):
            put(0, j, [(c.get("header", "").upper(), dict(bold=True, color="FFFFFF", size=8.5))], self.c["dark"], L if kinds[j] in ("text", "comment") else R)
        for i, row in enumerate(rows, start=1):
            fill = "F7F9FB" if i % 2 == 0 else "FFFFFF"
            for j, c in enumerate(cols):
                v = row[j] if j < len(row) else ""
                k = kinds[j]
                if isinstance(v, dict):
                    parts = [(fmt(v.get("value"), k if k not in ("text", "comment", "delta") else "decimal", self.cur), dict(bold=True))]
                    if v.get("delta") is not None:
                        txt, sg = fmt_delta(v["delta"])
                        good = (sg > 0) if c.get("good", "up") == "up" else (sg < 0)
                        parts.append(("  " + txt, dict(bold=True, size=8, color=INK2 if sg == 0 else (POS if good else NEG))))
                elif k == "delta":
                    txt, sg = fmt_delta(v, c.get("delta_format", "percent"))
                    good = (sg > 0) if c.get("good", "up") == "up" else (sg < 0)
                    parts = [(txt, dict(bold=True, color=INK2 if sg == 0 else (POS if good else NEG)))]
                elif k == "comment":
                    parts = [(str(v), dict(italic=True, color=INK2, size=9))]
                elif k == "text":
                    parts = [(str(v), dict(bold=j == 0))]
                else:
                    parts = [(fmt(v, k, self.cur), dict(bold=c.get("bold", False), color=INK2 if c.get("muted") else INK))]
                put(i, j, parts, fill, L if k in ("text", "comment") else R)
        if b.get("total"):
            i = len(rows) + 1
            for j, c in enumerate(cols):
                k = kinds[j]
                if j == 0:
                    v = "Total"
                elif k in ("currency", "integer", "decimal") and c.get("total", True) and not any(w in c.get("header", "").lower() for w in ("preço", "ticket", "média", "margem", "taxa")):
                    v = fmt(sum(r[j] for r in rows if j < len(r) and isinstance(r[j], (int, float))), k, self.cur)
                else:
                    v = ""
                put(i, j, [(v, dict(bold=True))], tint(self.c["a"], 0.85), L if j == 0 else R)
        if b.get("note"):
            p = self.d.add_paragraph()
            p.paragraph_format.space_before = Pt(4)
            self.runs(p, b["note"], size=8.5, italic=True, color=INK2)
        else:
            self.d.add_paragraph()

    def quote(self, b):
        p = self.d.add_paragraph()
        para_border_left(p, self.c["a"])
        p.paragraph_format.left_indent = Cm(0.4)
        self.runs(p, b.get("text", ""), size=12, italic=True, color=INK)
        if b.get("author"):
            p2 = self.d.add_paragraph()
            p2.paragraph_format.left_indent = Cm(0.4)
            self.runs(p2, "— " + b["author"], size=9.5, color=INK2)

    def image(self, b):
        try:
            self.d.add_picture(b["path"], width=Cm(min(self.width_cm, b.get("width_cm", self.width_cm))))
            if b.get("caption"):
                p = self.d.add_paragraph()
                self.runs(p, b["caption"], size=9, italic=True, color=INK2)
        except Exception as e:
            warnings.append(f"imagem {b.get('path')}: {e}")

    def build(self, out):
        for i, b in enumerate(self.spec.get("blocks", [])):
            t = str(b.get("type", "p")).lower()
            try:
                if t in ("cover", "capa"):
                    self.cover(b)
                elif t in ("h1", "h2", "h3"):
                    self.heading(b, int(t[1]))
                elif t in ("p", "paragraph", "texto"):
                    self.paragraph(b)
                elif t in ("bullets", "lista"):
                    self.lista(b)
                elif t in ("numbers", "numerada"):
                    self.lista(b, True)
                elif t in ("callout", "insight", "leitura"):
                    self.callout(b)
                elif t in ("kpis", "numeros"):
                    self.kpis(b)
                elif t in ("table", "tabela"):
                    self.table(b)
                elif t in ("quote", "citacao"):
                    self.quote(b)
                elif t in ("image", "imagem"):
                    self.image(b)
                elif t in ("pagebreak", "quebra"):
                    self.d.add_paragraph().add_run().add_break(WD_BREAK.PAGE)
                else:
                    warnings.append(f"bloco {i+1}: tipo '{t}' desconhecido; virou parágrafo")
                    self.paragraph(b)
            except Exception as e:
                warnings.append(f"bloco {i+1} ({t}): {e}")
        self.d.save(out)


def main():
    spec = json.load(open(sys.argv[1], encoding="utf-8"))
    d = Doc(spec)
    d.build(sys.argv[2])
    print(json.dumps({"ok": True, "blocks": len(spec.get("blocks", [])), "warnings": warnings}, ensure_ascii=False))


if __name__ == "__main__":
    main()
