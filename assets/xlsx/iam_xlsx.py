# -*- coding: utf-8 -*-
"""Gerador de planilhas do IAM (ferramenta create_xlsx).

Mesmo padrão das apresentações e documentos:
- abas com papéis claros: Painel (números e leitura), Dados (tabela do Excel), Resumo (fórmulas
  SUMIFS/COUNTIFS que recalculam), Premissas (entradas nomeadas) e Sobre (fonte e legenda);
- convenção de modelo: entrada em azul com fundo amarelo-claro, fórmula em preto, ligação com
  outra aba em verde;
- fórmulas vivas, nunca resultados fixos; formatos brasileiros; zero como "–";
- bases longas lidas de CSV/JSON/XLSX (sem limite de linhas no JSON da ferramenta).

Uso: python iam_xlsx.py spec.json saida.xlsx
"""
import csv
import datetime as dt
import json
import os
import re
import sys

from openpyxl import Workbook, load_workbook
from openpyxl.chart import BarChart, DoughnutChart, LineChart, PieChart, Reference
from openpyxl.chart.label import DataLabelList
from openpyxl.chart.shapes import GraphicalProperties
from openpyxl.formatting.rule import CellIsRule, ColorScaleRule, DataBarRule, FormulaRule, IconSetRule
from openpyxl.styles import Alignment, Border, Font, PatternFill, Side
from openpyxl.utils import get_column_letter
from openpyxl.workbook.defined_name import DefinedName
from openpyxl.worksheet.datavalidation import DataValidation
from openpyxl.worksheet.table import Table, TableStyleInfo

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
# temas do painel (visões): claro (Excel executivo), escuro (uso/custos), grafite (âmbar), navy (P&L executivo)
THEMES = {
    "claro": dict(bg="F3F5F9", card="FFFFFF", border="E2E7EF", ink="111827", muted="6B7280", grid="EDF0F5", band="F6F8FB", series=None, dark=False),
    "escuro": dict(bg="0E0E10", card="18181B", border="2A2A2E", ink="F4F4F5", muted="9B9BA3", grid="2A2A2E", band="1F1F23",
                   series=["5B7CFA", "A5B4FC", "34D399", "F59E0B", "F472B6", "94A3B8"], pos="34D399", neg="F87171", dark=True),
    "grafite": dict(bg="1B1B1B", card="262626", border="363636", ink="F5F5F5", muted="A3A3A3", grid="363636", band="2D2D2D",
                    series=["E8B04B", "8C8C8C", "7FB77E", "D97757", "6FA8DC", "BDBDBD"], pos="8BC48A", neg="E57373", dark=True),
    "navy": dict(bg="0A1628", card="0F213B", border="1E3A5F", ink="EAF1FB", muted="8FA3BF", grid="1E3A5F", band="13294A",
                 series=["1FC8B4", "2F80ED", "F2A93B", "EF5B5B", "A78BFA", "34D399"], pos="2DD4BF", neg="F87171", dark=True),
}
INK, INK2, LINE, PANEL = "1A1F2B", "5B6475", "DCE2EC", "F3F6FA"
POS, NEG = "0E8A4F", "C62828"
INPUT_FONT, INPUT_FILL, LINK_FONT = "0000FF", "FFF7D6", "008000"
warnings = []
HEADER_ROW = 5  # título, subtítulo, metadados, linha vazia, cabeçalho


def mix(h1, h2, t):
    a = [int(h1[i:i + 2], 16) for i in (0, 2, 4)]
    b = [int(h2[i:i + 2], 16) for i in (0, 2, 4)]
    return "".join(f"{round(x + (y - x) * t):02X}" for x, y in zip(a, b))


def numfmt(kind, cur="R$"):
    k = (kind or "").lower()
    return {
        "currency": f'"{cur}" #,##0.00;[Red]-"{cur}" #,##0.00;"–"',
        "currency0": f'"{cur}" #,##0;[Red]-"{cur}" #,##0;"–"',
        "integer": '#,##0;[Red]-#,##0;"–"',
        "decimal": '#,##0.00;[Red]-#,##0.00;"–"',
        "percent": '0.0%;[Red]-0.0%;"–"',
        "percent2": '0.00%;[Red]-0.00%;"–"',
        "delta": '+0.0%;[Red]-0.0%;0.0%',
        "delta_pct": '"▲ "0.0%;"▼ "0.0%;"–"',
        "compact": f'[>=1000000]"{cur} "0.0,,"M";[>=1000]"{cur} "0,"k";"{cur} "0',
        "compact_number": '[>=1000000]0.0,,"M";[>=1000]0.0,"k";0',
        "date": "dd/mm/yyyy",
        "datetime": "dd/mm/yyyy hh:mm",
        "month": "mmm/yyyy",
        "multiple": '0.0"x"',
        "text": "@",
    }.get(k, kind if k and k not in ("", "auto") else "General")


def safe_sheet(name, used):
    n = re.sub(r"[\[\]\*\?/\\:]", "-", str(name or "Planilha"))[:31] or "Planilha"
    base, i = n, 2
    while n.lower() in used:
        n = f"{base[:28]} {i}"
        i += 1
    used.add(n.lower())
    return n


def qsheet(name):
    return f"'{name}'" if re.search(r"[^A-Za-z0-9_]", name) else name


def slug(s):
    s = re.sub(r"[^A-Za-z0-9_]+", "_", str(s).strip()).strip("_").lower()
    import unicodedata
    s = unicodedata.normalize("NFKD", s).encode("ascii", "ignore").decode()
    s = re.sub(r"[^a-z0-9_]", "", s)
    if not s or s[0].isdigit():
        s = "v_" + s
    return s[:40]


# ---------------- leitura de bases longas ----------------
def parse_number(v):
    if isinstance(v, (int, float)) or v is None:
        return v
    s = str(v).strip()
    if s == "":
        return None
    t = s.replace("R$", "").replace("%", "").replace(" ", "").replace(" ", "")
    if re.fullmatch(r"-?\d{1,3}(\.\d{3})+(,\d+)?", t) or re.fullmatch(r"-?\d+,\d+", t):
        t = t.replace(".", "").replace(",", ".")
    elif re.fullmatch(r"-?\d{1,3}(,\d{3})+(\.\d+)?", t):
        t = t.replace(",", "")
    try:
        x = float(t)
        if s.endswith("%"):
            x /= 100
        return int(x) if x.is_integer() and "." not in t and "e" not in t.lower() else x
    except ValueError:
        return s


def parse_date(s):
    if isinstance(s, (dt.date, dt.datetime)):
        return s
    st = str(s).strip()
    for f in ("%Y-%m-%d", "%d/%m/%Y", "%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S", "%d/%m/%Y %H:%M"):
        try:
            return dt.datetime.strptime(st[:19], f)
        except ValueError:
            pass
    return None


def load_rows(src, base_dir):
    """Lê CSV (vírgula ou ponto e vírgula), JSON (lista de listas ou de objetos) ou XLSX. Devolve (cabeçalho, linhas)."""
    p = src if os.path.isabs(src) else os.path.join(base_dir, src)
    ext = os.path.splitext(p)[1].lower()
    if ext in (".csv", ".txt", ".tsv"):
        raw = open(p, "rb").read()
        for enc in ("utf-8-sig", "cp1252", "latin-1"):
            try:
                text = raw.decode(enc)
                break
            except UnicodeDecodeError:
                continue
        sample = text[:5000]
        delim = "\t" if ext == ".tsv" or sample.count("\t") > sample.count(";") else (";" if sample.count(";") > sample.count(",") else ",")
        rows = list(csv.reader(text.splitlines(), delimiter=delim))
        return rows[0], [[parse_number(c) for c in r] for r in rows[1:] if any(str(c).strip() for c in r)]
    if ext == ".json":
        data = json.load(open(p, encoding="utf-8"))
        if isinstance(data, dict):
            data = data.get("rows") or data.get("data") or next((v for v in data.values() if isinstance(v, list)), [])
        if data and isinstance(data[0], dict):
            hdr = list(data[0].keys())
            return hdr, [[r.get(h) for h in hdr] for r in data]
        return data[0], data[1:]
    if ext in (".xlsx", ".xlsm"):
        wb = load_workbook(p, read_only=True, data_only=True)
        ws = wb.worksheets[0]
        it = ws.iter_rows(values_only=True)
        hdr = [str(h) if h is not None else "" for h in next(it)]
        return hdr, [list(r) for r in it if any(c is not None for c in r)]
    raise ValueError(f"formato de base não suportado: {ext} (use CSV, JSON ou XLSX)")


def infer_format(values):
    vals = [v for v in values[:500] if v not in (None, "")]
    if not vals:
        return "text"
    if all(isinstance(v, (dt.date, dt.datetime)) or (isinstance(v, str) and parse_date(v)) for v in vals):
        return "date"
    nums = [v for v in vals if isinstance(v, (int, float))]
    if len(nums) >= 0.9 * len(vals):
        if all(isinstance(v, int) or float(v).is_integer() for v in nums):
            return "integer"
        if all(-1.5 <= v <= 1.5 for v in nums) and len(nums) > 3:
            return "decimal"
        return "decimal"
    return "text"


class Book:
    def __init__(self, spec, base_dir):
        self.spec = spec
        self.base_dir = base_dir
        pal = str(spec.get("palette", "analytics")).lower()
        if pal not in PALETTES:
            warnings.append(f"paleta '{pal}' não existe; usei analytics")
            pal = "analytics"
        self.c = dict(PALETTES[pal])
        for k, v in (spec.get("colors") or {}).items():
            if k in self.c and re.fullmatch(r"[0-9A-Fa-f]{6}", str(v).lstrip("#")):
                self.c[k] = str(v).lstrip("#").upper()
        self.font = spec.get("font", "Arial")
        self.cur = spec.get("currency", "R$")
        self.wb = Workbook()
        self.wb.remove(self.wb.active)
        self.used = set()
        self.tables = {}  # aba -> dict(header_row, first, last, cols{nome: letra}, table)
        self.index = []   # (aba, descrição) para a aba Sobre
        self.names = {}
        self.name_values = {}
        self.dash = None
        self.dash_charts = []
        self.big_note = False
        self.sparks = {}
        self.th = None

    # ---------- estilos ----------
    def F(self, size=10, bold=False, color=INK, italic=False):
        return Font(name=self.font, size=size, bold=bold, color=color, italic=italic)

    def fill(self, color):
        return PatternFill("solid", start_color=color, end_color=color)

    def head(self, ws, title, subtitle=None, meta=None):
        ws.sheet_view.showGridLines = False
        ws["A1"] = title or ws.title
        ws["A1"].font = self.F(16, True, self.c["dark"])
        ws.row_dimensions[1].height = 26
        if subtitle:
            ws["A2"] = subtitle
            ws["A2"].font = self.F(10, False, INK2)
        m = meta or []
        sp = self.spec
        if not m:
            if sp.get("source"):
                m.append("Fonte: " + sp["source"])
            if sp.get("period"):
                m.append("Período: " + sp["period"])
            m.append("Atualizado em " + dt.date.today().strftime("%d/%m/%Y"))
        ws["A3"] = " · ".join(m)
        ws["A3"].font = self.F(8.5, False, "9AA3B2")

    def header_cells(self, ws, row, headers, start_col=1):
        thin = Side(style="thin", color=self.c["dark"])
        for j, h in enumerate(headers):
            cell = ws.cell(row=row, column=start_col + j, value=h)
            cell.font = self.F(10, True, "FFFFFF")
            cell.fill = self.fill(self.c["dark"])
            cell.alignment = Alignment(horizontal="left" if j == 0 else "center", vertical="center", wrap_text=True, indent=1 if j == 0 else 0)
            cell.border = Border(bottom=thin)
        ws.row_dimensions[row].height = 30

    # ---------- aba de dados ----------
    def data_sheet(self, sh):
        name = safe_sheet(sh.get("name", "Dados"), self.used)
        ws = self.wb.create_sheet(name)
        cols = [c if isinstance(c, dict) else {"header": str(c)} for c in sh.get("columns", [])]
        rows = sh.get("rows") or []
        if sh.get("rows_from"):
            try:
                hdr, rows = load_rows(sh["rows_from"], self.base_dir)
                hdr = [str(h).strip() for h in hdr]
                if not cols:
                    cols = [{"header": h} for h in hdr]
                else:
                    # casa as colunas descritas com o arquivo pelo NOME do cabeçalho (não pela posição)
                    norm = lambda x: slug(x)
                    hidx = {norm(h): i for i, h in enumerate(hdr)}
                    data_c = [c for c in cols if not c.get("formula")]
                    missing = [c["header"] for c in data_c if norm(c["header"]) not in hidx]
                    if missing and len(data_c) == len(hdr):
                        pass  # mesma quantidade: o modelo renomeou os cabeçalhos; fica pela posição
                    elif missing:
                        raise ValueError(f"colunas {missing} não existem em {sh['rows_from']} (cabeçalho do arquivo: {hdr})")
                    else:
                        known = {norm(c["header"]) for c in data_c}
                        extra = [{"header": h} for h in hdr if norm(h) not in known]
                        if extra:
                            # colunas do arquivo que não foram descritas entram antes das calculadas
                            fpos = next((i for i, c in enumerate(cols) if c.get("formula")), len(cols))
                            cols = cols[:fpos] + extra + cols[fpos:]
                        order = [hidx[norm(c["header"])] for c in cols if not c.get("formula")]
                        rows = [[r[i] if i < len(r) else None for i in order] for r in rows]
            except Exception as e:
                raise ValueError(f"não li {sh['rows_from']}: {e}") from e
        data_cols = [c for c in cols if not c.get("formula")]
        if not data_cols:
            raise ValueError("aba de dados sem colunas (defina columns ou use rows_from com cabeçalho)")
        if not rows:
            raise ValueError("aba de dados sem linhas (rows vazio ou rows_from não carregou dados)")
        # formatos inferidos onde não foram dados
        for j, c in enumerate(data_cols):
            if not c.get("format"):
                c["format"] = infer_format([r[j] if j < len(r) else None for r in rows])
        self.head(ws, sh.get("title", name), sh.get("subtitle"))
        hr = HEADER_ROW
        headers = [c.get("header", f"Coluna {i+1}") for i, c in enumerate(cols)]
        if len(set(headers)) != len(headers):
            warnings.append(f"aba {name}: cabeçalhos repetidos; renomeie para a tabela funcionar")
        self.header_cells(ws, hr, headers)
        letters = {h: get_column_letter(i + 1) for i, h in enumerate(headers)}
        first = hr + 1
        n = len(rows)
        if n > 300000:
            warnings.append(f"aba {name}: {n} linhas; acima de ~300 mil o Excel fica lento, considere resumir")
        fmts = [numfmt(c.get("format"), self.cur) for c in cols]
        aligns = [Alignment(horizontal="left" if (c.get("format") in (None, "text") or i == 0) else "right", vertical="center", indent=1 if i == 0 else 0) for i, c in enumerate(cols)]
        is_input = [bool(c.get("input")) for c in cols]
        big = n > 60000
        for i, r in enumerate(rows):
            rr = first + i
            k = 0
            for j, c in enumerate(cols):
                if c.get("formula"):
                    f = c["formula"]
                    f = re.sub(r"\{([^}]+)\}", lambda m: f"{letters.get(m.group(1), 'A')}{rr}" if m.group(1) in letters else m.group(0), f)
                    if not f.startswith("="):
                        f = "=" + f
                    v = f
                else:
                    v = r[k] if k < len(r) else None
                    k += 1
                    if c.get("format") in ("date", "datetime", "month") and isinstance(v, str):
                        v = parse_date(v) or v
                    elif c.get("format") in ("text",) and v is not None:
                        v = str(v)
                cell = ws.cell(row=rr, column=j + 1, value=v)
                if fmts[j] != "General":
                    cell.number_format = fmts[j]
                    if c.get("format") == "delta_pct" and not big:
                        pass
                if not big:
                    cell.font = self.F(10, j == 0 and c.get("bold_first", False), INPUT_FONT if is_input[j] else (LINK_FONT if isinstance(v, str) and v.startswith("=") and "!" in v else INK))
                    cell.alignment = aligns[j]
                    if is_input[j]:
                        cell.fill = self.fill(INPUT_FILL)
                elif is_input[j]:
                    cell.font = self.F(10, False, INPUT_FONT)
        last = first + max(n, 1) - 1
        # tabela do Excel: filtro, faixas, referências estruturadas
        tname = slug("t_" + name)[:30]
        if n and sh.get("table", True):
            ref = f"A{hr}:{get_column_letter(len(cols))}{last}"
            t = Table(displayName=tname, ref=ref)
            t.tableStyleInfo = TableStyleInfo(name="TableStyleLight1", showRowStripes=sh.get("style") != "monitor", showColumnStripes=False)
            ws.add_table(t)
        # totais (SUBTOTAL ignora linhas filtradas)
        tot_row = None
        totals = sh.get("totals", True)
        if n and totals:
            tot_row = last + 1
            top = Side(style="double", color=self.c["dark"])
            for j, c in enumerate(cols):
                cell = ws.cell(row=tot_row, column=j + 1)
                cell.fill = self.fill(PANEL)
                cell.border = Border(top=top)
                cell.font = self.F(10, True)
            ws.cell(row=tot_row, column=1, value="Total" if n < 20 else f"Total ({n:,} linhas)".replace(",", "."))
            tmap = totals if isinstance(totals, dict) else {}
            for j, c in enumerate(cols):
                agg = c.get("total") or tmap.get(c.get("header"))
                if tmap and not agg:
                    continue
                if agg is None:
                    hl = c.get("header", "").lower()
                    agg = "sum" if c.get("format") in ("currency", "currency0", "integer", "decimal") and not any(w in hl for w in ("preço", "preco", "ticket", "média", "media", "taxa", "%", "margem", "ano", "id", "código", "codigo", "cep", "unit")) else None
                    if c.get("format") in ("percent", "percent2") and not c.get("formula"):
                        agg = None
                code = {"sum": 109, "avg": 101, "average": 101, "count": 103, "min": 105, "max": 104}.get(str(agg).lower()) if agg else None
                if code and j > 0:
                    L = get_column_letter(j + 1)
                    cell = ws.cell(row=tot_row, column=j + 1, value=f"=SUBTOTAL({code},{L}{first}:{L}{last})")
                    cell.number_format = fmts[j] if fmts[j] != "General" else numfmt("decimal")
                    cell.alignment = Alignment(horizontal="right")
        # larguras pelo conteúdo
        for j, c in enumerate(cols):
            L = get_column_letter(j + 1)
            if c.get("width"):
                ws.column_dimensions[L].width = c["width"]
                continue
            sample = [rows[i][j] if not c.get("formula") and j < len(rows[i]) else 0 for i in range(min(n, 300))] if rows else []
            ln = max([len(str(c.get("header", "")))] + [len(f"{v:,.2f}") + 4 if isinstance(v, float) else len(str(v)) for v in sample if v is not None])
            if c.get("format") in ("currency", "currency0"):
                ln += 4
            if c.get("format") in ("date",):
                ln = max(ln, 11)
            ws.column_dimensions[L].width = max(9, min(50, ln * 1.1 + 2))
        # cabeçalho e primeira coluna fixos
        ws.freeze_panes = ws.cell(row=hr + 1, column=2 if len(cols) > 6 else 1)
        # listas de opções (validação)
        for j, c in enumerate(cols):
            if c.get("options"):
                opts = ",".join(str(o) for o in c["options"])
                dv = DataValidation(type="list", formula1=f'"{opts}"', allow_blank=True)
                L = get_column_letter(j + 1)
                dv.add(f"{L}{first}:{L}{max(last, first + 500)}")
                ws.add_data_validation(dv)
        # formatação condicional (barra de dados em base longa vira ruído e cobre os números: só em tabelas curtas)
        conds = sh.get("conditional", [])
        if n > 200:
            if any(c.get("type", "data_bar") == "data_bar" for c in conds):
                warnings.append(f"aba {name}: barra de dados ignorada em base com {n} linhas; use num resumo ou no painel (ranking)")
            conds = [c for c in conds if c.get("type", "data_bar") != "data_bar"]
        self.conditional(ws, conds, cols, letters, first, last)
        # estilo "monitor": faixas na cor da marca e cabeçalho colorido (tabelas curtas de acompanhamento)
        if sh.get("style") == "monitor" and n <= 3000:
            band = mix(self.c["a"], "FFFFFF", 0.9)
            for i in range(n):
                if i % 2 == 0:
                    for j in range(len(cols)):
                        ws.cell(row=first + i, column=j + 1).fill = self.fill(band)
            for j in range(len(cols)):
                ws.cell(row=hr, column=j + 1).fill = self.fill(self.c["a"])
        # notas
        nr = (tot_row or last) + 2
        for note in sh.get("notes", []):
            ws.cell(row=nr, column=1, value=note).font = self.F(9, False, INK2, True)
            nr += 1
        self.print_setup(ws, hr)
        if n > 1000:
            # base grande: a impressão (e a prévia) mostra só o começo; o arquivo tem tudo
            ws.print_area = f"A1:{get_column_letter(len(cols))}{first + 199}"
            self.big_note = True
        vmax = {}
        for j, c in enumerate(data_cols):
            nums = [abs(r[j]) for r in rows[:5000] if j < len(r) and isinstance(r[j], (int, float))]
            if nums:
                vmax[c["header"]] = max(nums)
        self.tables[name] = dict(ws=ws, header_row=hr, first=first, last=last, cols=letters, table=tname, rows=rows, vmax=vmax,
                                 colspec=cols, tot_row=tot_row)
        self.index.append((name, sh.get("description") or sh.get("subtitle") or f"{n:,} linhas".replace(",", ".")))
        for ch in sh.get("charts", []):
            ch.setdefault("sheet", name)
            if ch.get("position") and not ch.get("anchor"):
                ch["anchor"] = ch["position"]
            self.chart(ws, ch, default_anchor=f"{get_column_letter(len(cols) + 2)}{hr}")
        return name

    def conditional(self, ws, rules, cols, letters, first, last):
        for cf in rules:
            col = cf.get("column")
            if col not in letters:
                warnings.append(f"formatação condicional: coluna '{col}' não existe")
                continue
            L = letters[col]
            rng = f"{L}{first}:{L}{last}"
            t = cf.get("type", "data_bar")
            if t == "data_bar":
                ws.conditional_formatting.add(rng, DataBarRule(start_type="min", end_type="max", color=self.c["a"]))
            elif t == "color_scale":
                lo, hi = ("63BE7B", "F8696B") if cf.get("reverse") else ("F8696B", "63BE7B")
                ws.conditional_formatting.add(rng, ColorScaleRule(start_type="min", start_color=lo, mid_type="percentile", mid_value=50, mid_color="FFEB84", end_type="max", end_color=hi))
            elif t == "icons":
                ws.conditional_formatting.add(rng, IconSetRule("3Arrows", "percent", [0, 33, 67]))
            elif t in ("negative_red", "delta"):
                ws.conditional_formatting.add(rng, CellIsRule(operator="lessThan", formula=["0"], font=Font(color=NEG, bold=True)))
                if t == "delta":
                    ws.conditional_formatting.add(rng, CellIsRule(operator="greaterThan", formula=["0"], font=Font(color=POS, bold=True)))
            elif t == "highlight":
                op = {">": "greaterThan", "<": "lessThan", ">=": "greaterThanOrEqual", "<=": "lessThanOrEqual", "=": "equal"}.get(cf.get("op", ">"), "greaterThan")
                ws.conditional_formatting.add(rng, CellIsRule(operator=op, formula=[str(cf.get("value", 0))], fill=self.fill(mix(self.c["b"], "FFFFFF", 0.85)), font=Font(color=self.c["b"], bold=True)))

    def print_setup(self, ws, hr):
        ws.page_setup.orientation = "landscape"
        ws.page_setup.paperSize = 9
        ws.page_setup.fitToWidth = 1
        ws.page_setup.fitToHeight = 0
        ws.sheet_properties.pageSetUpPr.fitToPage = True
        ws.print_title_rows = f"{hr}:{hr}"

    # ---------- resumo com fórmulas (tabela dinâmica que recalcula) ----------
    def summary_sheet(self, sh):
        src = sh.get("from")
        by = sh.get("by")
        if not src or not by:
            raise ValueError("resumo exige 'from' e 'by' (e 'values'); widgets/gráficos ficam no tipo dashboard, não no resumo")
        T = self.tables.get(src)
        if not T:
            raise ValueError(f"não achei a aba de dados '{src}' (from)")
        if by not in T["cols"]:
            raise ValueError(f"coluna '{by}' não existe em {src}")
        values = sh.get("values", [{"agg": "count"}])
        for v in values:
            col = v.get("column")
            if col and col not in T["cols"]:
                raise ValueError(f"coluna '{col}' de values não existe em {src}")
        name = safe_sheet(sh.get("name", "Resumo"), self.used)
        ws = self.wb.create_sheet(name)
        self.head(ws, sh.get("title", name), sh.get("subtitle") or f"Calculado a partir da aba {src} (fórmulas que recalculam quando os dados mudam)")
        # chaves e ordem calculadas aqui; os números ficam em fórmulas
        bi = [c["header"] for c in T["colspec"] if not c.get("formula")].index(by) if by in [c["header"] for c in T["colspec"] if not c.get("formula")] else None
        period = str(sh.get("period") or "").lower()
        period = {"mes": "month", "mês": "month", "mensal": "month", "monthly": "month"}.get(period, period)
        keys = {}
        for r in T["rows"]:
            k = r[bi] if bi is not None and bi < len(r) else None
            if k in (None, ""):
                continue
            if period == "month":
                d = parse_date(k)
                if not d:
                    continue
                k = dt.datetime(d.year, d.month, 1)
            keys.setdefault(k, 0)
            keys[k] += self.row_value(T, r, values[0].get("column")) if values[0].get("agg", "sum") != "count" else 1
        if not keys:
            raise ValueError(f"resumo '{name}' sem linhas (by='{by}' não produziu grupos)")
        if period == "month":
            order = sorted(keys)
        else:
            order = sorted(keys, key=lambda k: keys[k], reverse=sh.get("sort", "desc") == "desc") if sh.get("sort", "desc") != "none" else list(keys)
        if sh.get("top"):
            order = order[: int(sh["top"])] if period != "month" else order[-int(sh["top"]):]
        hr = HEADER_ROW
        heads = [sh.get("by_label", by)]
        for v in values:
            heads.append(v.get("label") or (f"{v.get('column')} ({ {'sum':'soma','avg':'média','count':'qtde','min':'mín','max':'máx'}.get(v.get('agg','sum'),'') })" if v.get("column") else "Quantidade"))
        share = sh.get("share_of")
        if share:
            heads.append(f"% do total de {share}")
        growth = sh.get("growth")
        if growth:
            heads.append(growth if isinstance(growth, str) else ("vs mês anterior" if period == "month" else "vs anterior"))
        self.header_cells(ws, hr, heads)
        sq = qsheet(src)
        rng = lambda col: f"{sq}!${T['cols'][col]}${T['first']}:${T['cols'][col]}${T['last']}"
        first = hr + 1
        for i, k in enumerate(order):
            rr = first + i
            kc = ws.cell(row=rr, column=1, value=k)
            kc.font = self.F(10, True)
            kc.alignment = Alignment(indent=1, horizontal="left")
            if period == "month":
                kc.number_format = "mmm/yyyy"
            for j, v in enumerate(values):
                agg, col = v.get("agg", "sum"), v.get("column")
                crit = f'{rng(by)},">="&$A{rr},{rng(by)},"<"&EDATE($A{rr},1)' if period == "month" else f"{rng(by)},$A{rr}"
                if agg == "count" or not col:
                    f = f"=COUNTIFS({crit})"
                elif col not in T["cols"]:
                    warnings.append(f"resumo '{name}': coluna '{col}' não existe")
                    f = None
                elif agg in ("avg", "average", "media"):
                    f = f"=IFERROR(AVERAGEIFS({rng(col)},{crit}),0)"
                elif agg == "min":
                    f = f"=_xlfn.MINIFS({rng(col)},{crit})"
                elif agg == "max":
                    f = f"=_xlfn.MAXIFS({rng(col)},{crit})"
                else:
                    f = f"=SUMIFS({rng(col)},{crit})"
                cell = ws.cell(row=rr, column=2 + j, value=f)
                cell.font = self.F(10, False, LINK_FONT)
                cell.number_format = numfmt(v.get("format") or ("integer" if agg == "count" else "decimal"), self.cur)
        last = first + max(len(order), 1) - 1
        tot = last + 1
        top = Side(style="double", color=self.c["dark"])
        for j in range(len(heads)):
            cell = ws.cell(row=tot, column=1 + j)
            cell.fill, cell.border, cell.font = self.fill(PANEL), Border(top=top), self.F(10, True)
        ws.cell(row=tot, column=1, value="Total")
        for j, v in enumerate(values):
            L = get_column_letter(2 + j)
            if v.get("agg", "sum") in ("sum", "count"):
                c_ = ws.cell(row=tot, column=2 + j, value=f"=SUM({L}{first}:{L}{last})")
                c_.number_format = numfmt(v.get("format") or ("integer" if v.get("agg") == "count" else "decimal"), self.cur)
        if share:
            sj = next((j for j, v in enumerate(values) if v.get("column") == share), 0)
            L = get_column_letter(2 + sj)
            pc = len(heads)
            for rr in range(first, last + 1):
                c_ = ws.cell(row=rr, column=pc, value=f"=IFERROR({L}{rr}/${L}${tot},0)")
                c_.number_format = numfmt("percent")
            ws.cell(row=tot, column=pc, value=f"=SUM({get_column_letter(pc)}{first}:{get_column_letter(pc)}{last})").number_format = numfmt("percent")
            ws.conditional_formatting.add(f"{get_column_letter(pc)}{first}:{get_column_letter(pc)}{last}", DataBarRule(start_type="num", start_value=0, end_type="max", color=self.c["a"]))
        if growth:
            gc = len(heads)
            L = get_column_letter(2)
            for rr in range(first, last + 1):
                c_ = ws.cell(row=rr, column=gc, value=(f"=IFERROR({L}{rr}/{L}{rr-1}-1,\"\")" if rr > first else None))
                c_.number_format = numfmt("delta_pct")
                c_.alignment = Alignment(horizontal="right")
            GL = get_column_letter(gc)
            ws.conditional_formatting.add(f"{GL}{first}:{GL}{last}", CellIsRule(operator="greaterThan", formula=["0"], font=Font(color=POS, bold=True)))
            ws.conditional_formatting.add(f"{GL}{first}:{GL}{last}", CellIsRule(operator="lessThan", formula=["0"], font=Font(color=NEG, bold=True)))
        ws.column_dimensions["A"].width = max(14, min(40, max([len(str(k)) if not isinstance(k, dt.datetime) else 9 for k in order] + [len(heads[0])]) * 1.15 + 2))
        for j in range(1, len(heads)):
            ws.column_dimensions[get_column_letter(j + 1)].width = max(14, len(heads[j]) * 1.05)
        ws.freeze_panes = ws.cell(row=hr + 1, column=1)
        self.print_setup(ws, hr)
        self.tables[name] = dict(ws=ws, header_row=hr, first=first, last=last, cols={h: get_column_letter(i + 1) for i, h in enumerate(heads)},
                                 table=None, rows=[[k] for k in order], vmax={heads[1]: max([abs(keys[k]) for k in order] or [0])},
                                 colspec=[{"header": heads[0], "format": "month" if period == "month" else None}] + [{"header": heads[1 + j], "format": v.get("format") or ("integer" if v.get("agg") == "count" else "decimal")} for j, v in enumerate(values)] + ([{"header": f"% do total de {share}", "format": "percent"}] if share else []) + ([{"header": heads[-1], "format": "delta_pct"}] if growth else []),
                                 tot_row=tot)
        self.index.append((name, sh.get("description") or f"{heads[1]} por {by}, calculado da aba {src}"))
        for ch in sh.get("charts", []) or ([sh["chart"]] if sh.get("chart") else []):
            ch.setdefault("sheet", name)
            ch.setdefault("categories", heads[0])
            ch.setdefault("values", [heads[1]])
            self.chart(ws, ch, default_anchor=f"{get_column_letter(len(heads) + 2)}{hr}")

    def row_value(self, T, r, col):
        """Valor de uma coluna numa linha, inclusive coluna calculada simples ({A}*{B}*(1-nome)), só para ordenar."""
        raw = [c["header"] for c in T["colspec"] if not c.get("formula")]
        if col in raw:
            i = raw.index(col)
            v = r[i] if i < len(r) else 0
            return v if isinstance(v, (int, float)) else 0
        spec = next((c for c in T["colspec"] if c.get("header") == col and c.get("formula")), None)
        if not spec:
            return 1
        expr = spec["formula"].lstrip("=")
        expr = re.sub(r"\{([^}]+)\}", lambda m: f"({self.row_value(T, r, m.group(1))})", expr)
        for nm, val in self.name_values.items():
            expr = re.sub(rf"\b{nm}\b", f"({val})", expr)
        if not re.fullmatch(r"[0-9eE+\-*/(). ]+", expr):
            return 0
        try:
            return float(eval(expr, {"__builtins__": {}}, {}))
        except Exception:
            return 0

    # ---------- premissas nomeadas ----------
    def inputs_sheet(self, sh):
        name = safe_sheet(sh.get("name", "Premissas"), self.used)
        ws = self.wb.create_sheet(name)
        self.head(ws, sh.get("title", "Premissas"), sh.get("subtitle", "Células em azul com fundo amarelo são entradas: altere aqui e todo o arquivo recalcula."))
        hr = HEADER_ROW
        self.header_cells(ws, hr, ["Premissa", "Valor", "Unidade / formato", "Fonte ou observação"])
        for i, it in enumerate(sh.get("items", [])):
            rr = hr + 1 + i
            ws.cell(row=rr, column=1, value=it.get("label", "")).font = self.F(10, True)
            v = it.get("value")
            c_ = ws.cell(row=rr, column=2, value=v)
            c_.font, c_.fill = self.F(10, False, INPUT_FONT if not (isinstance(v, str) and v.startswith("=")) else INK), self.fill(INPUT_FILL)
            c_.number_format = numfmt(it.get("format", "decimal"), self.cur)
            c_.alignment = Alignment(horizontal="right")
            ws.cell(row=rr, column=3, value=it.get("unit", "")).font = self.F(9.5, False, INK2)
            ws.cell(row=rr, column=4, value=it.get("note", "")).font = self.F(9.5, False, INK2, True)
            nm = slug(it.get("name") or it.get("label", f"premissa_{i+1}"))
            try:
                self.wb.defined_names[nm] = DefinedName(nm, attr_text=f"{qsheet(name)}!$B${rr}")
                if isinstance(v, (int, float)):
                    self.name_values[nm] = v
                self.names[nm] = f"{name}!B{rr}"
            except Exception:
                pass
        for L, w in (("A", 34), ("B", 16), ("C", 18), ("D", 50)):
            ws.column_dimensions[L].width = w
        self.index.append((name, "Entradas do modelo (nomes: " + ", ".join(list(self.names)[:6]) + ("…" if len(self.names) > 6 else "") + ")"))

    # ---------- painel (visões) ----------
    def theme(self, key):
        key = str(key or "claro").lower()
        key = {"light": "claro", "dark": "escuro", "preto": "escuro", "black": "escuro", "azul": "navy", "marinho": "navy", "ambar": "grafite", "âmbar": "grafite"}.get(key, key)
        if key not in THEMES:
            warnings.append(f"tema '{key}' não existe; usei claro (temas: {', '.join(THEMES)})")
            key = "claro"
        th = dict(THEMES[key], name=key)
        base = [self.c["a"], self.c["b"], self.c["c"], mix(self.c["a"], "FFFFFF", 0.45), self.c["dark"], "9AA3B2"]
        if th["dark"]:
            base = [mix(x, "FFFFFF", 0.3) if x == self.c["dark"] else x for x in base]
        if not th.get("series") or self.spec.get("colors"):
            th["series"] = base
        th.setdefault("pos", POS)
        th.setdefault("neg", NEG)
        return th

    def ucol(self, u):
        """coluna (1-based) do início da unidade u da grade de 12."""
        return 2 + 2 * u

    def uend(self, u):
        return 2 + 2 * u  # última coluna de conteúdo da unidade u

    def span_px(self, ws, c1, c2):
        return sum(int((ws.column_dimensions[get_column_letter(c)].width or 8.43) * 7 + 5) for c in range(c1, c2 + 1))

    def rows_px(self, ws, r1, r2):
        return sum(int((ws.row_dimensions[r].height or 15) * 4 / 3) for r in range(r1, r2 + 1))

    def paint(self, ws, r1, c1, r2, c2, color):
        f = self.fill(color)
        for r in range(r1, r2 + 1):
            for c in range(c1, c2 + 1):
                ws.cell(row=r, column=c).fill = f

    def card(self, ws, r1, c1, r2, c2, color=None, border=None):
        th = self.th
        self.paint(ws, r1, c1, r2, c2, color or th["card"])
        s = Side(style="thin", color=border or th["border"])
        for r in range(r1, r2 + 1):
            for c in range(c1, c2 + 1):
                ws.cell(row=r, column=c).border = Border(top=s if r == r1 else None, bottom=s if r == r2 else None,
                                                         left=s if c == c1 else None, right=s if c == c2 else None)

    def put(self, ws, r, c1, c2, value, size=10, bold=False, color=None, align="left", fmt=None, indent=1, wrap=False, valign="center", r2=None):
        cell = ws.cell(row=r, column=c1, value=value)
        cell.font = self.F(size, bold, color or self.th["ink"])
        cell.alignment = Alignment(horizontal=align, vertical=valign, indent=indent if align in ("left", "right") else 0, wrap_text=wrap)
        if fmt:
            cell.number_format = fmt
        if c2 > c1 or (r2 and r2 > r):
            ws.merge_cells(start_row=r, start_column=c1, end_row=r2 or r, end_column=c2)
        return cell

    def resolve_range(self, ref, sheet=None, column=None):
        """'Aba!B6:B17' ou {sheet, column} -> (texto do intervalo, T, letra)"""
        if isinstance(ref, str) and "!" in ref:
            return ref, None, None
        if isinstance(ref, dict):
            sheet, column = ref.get("sheet", sheet), ref.get("column", column)
        T = self.tables.get(sheet) or next((t for t in self.tables.values() if column in t["cols"]), None)
        if not T or column not in T["cols"]:
            return None, None, None
        L = T["cols"][column]
        return f"{qsheet(T['ws'].title)}!${L}${T['first']}:${L}${T['last']}", T, L

    def kpi_value(self, k):
        v = k.get("formula") or k.get("value")
        if v is None and k.get("column"):
            rng, T, L = self.resolve_range(None, k.get("sheet"), k["column"])
            if rng:
                if T.get("tot_row") and T.get("table") is None and k.get("agg", "sum") in ("sum", "count") and not k.get("sheet_raw"):
                    pass
                fn = {"sum": "SUM", "avg": "AVERAGE", "average": "AVERAGE", "count": "COUNTA", "min": "MIN", "max": "MAX", "last": None}.get(k.get("agg", "sum"), "SUM")
                if fn is None:
                    v = f"=INDEX({rng},ROWS({rng}))"
                else:
                    v = f"={fn}({rng})"
                if k.get("divide_by"):
                    v += f"/{k['divide_by']}"
            else:
                warnings.append(f"painel: KPI '{k.get('label')}' aponta para coluna que não existe")
        return v

    def icon_png(self, name, color, px=40):
        d = os.environ.get("IAM_ICONS", "")
        if not d or not name:
            return None
        try:
            from PIL import Image as PImage, ImageDraw
            alias = {}
            ap = os.path.join(d, "aliases.json")
            if os.path.exists(ap):
                alias = json.load(open(ap, encoding="utf-8"))
            nm = alias.get(name, name)
            p = os.path.join(d, nm + ".png")
            if not os.path.exists(p):
                warnings.append(f"ícone '{name}' não existe (veja a lista em ~/.iam/assets/icons)")
                return None
            S = px * 4
            im = PImage.new("RGBA", (S, S), (0, 0, 0, 0))
            dr = ImageDraw.Draw(im)
            rgb = tuple(int(color[i:i + 2], 16) for i in (0, 2, 4))
            dr.ellipse((0, 0, S - 1, S - 1), fill=rgb + (255,))
            ic = PImage.open(p).convert("RGBA").resize((int(S * 0.52),) * 2, PImage.LANCZOS)
            im.alpha_composite(ic, ((S - ic.width) // 2, (S - ic.height) // 2))
            im = im.resize((px, px), PImage.LANCZOS)
            out = os.path.join(self.tmpdir(), f"ic_{nm}_{color}.png")
            im.save(out)
            return out
        except Exception as e:
            warnings.append(f"ícone '{name}': {e}")
            return None

    def tmpdir(self):
        if not getattr(self, "_tmp", None):
            import tempfile
            self._tmp = tempfile.mkdtemp(prefix="iam_xlsx_")
        return self._tmp

    def dashboard_sheet(self, sh):
        name = safe_sheet(sh.get("name", "Painel"), self.used)
        ws = self.wb.create_sheet(name, 0)
        th = self.th = self.theme(sh.get("theme") or self.spec.get("theme"))
        ws.sheet_view.showGridLines = False
        ws.sheet_view.zoomScale = sh.get("zoom", 90)
        ws.column_dimensions["A"].width = 2.5
        for u in range(12):
            ws.column_dimensions[get_column_letter(self.ucol(u))].width = sh.get("unit_width", 9.5)
            ws.column_dimensions[get_column_letter(self.ucol(u) + 1)].width = 1.6
        W = self.ucol(11)  # última coluna de conteúdo
        ws.column_dimensions[get_column_letter(W + 1)].width = 2.5
        self.sparks.setdefault(name, [])
        r = 2
        ws.row_dimensions[1].height = 10
        C1 = self.ucol(0)
        per = sh.get("period") or self.spec.get("period")
        if sh.get("eyebrow") or per:
            ws.row_dimensions[r].height = 20
            self.put(ws, r, C1, self.ucol(8), str(sh.get("eyebrow", "")).upper(), 8.5, True, th["muted"], indent=0)
            if per:
                self.put(ws, r, self.ucol(10), W, per, 8.5, True, th["ink"], align="center")
                s = Side(style="thin", color=th["border"])
                for c in range(self.ucol(10), W + 1):
                    ws.cell(row=r, column=c).border = Border(top=s, bottom=s, left=s if c == self.ucol(10) else None, right=s if c == W else None)
                    ws.cell(row=r, column=c).fill = self.fill(th["card"])
            r += 1
        self.put(ws, r, C1, W, sh.get("title", self.spec.get("title", "Painel")), 18, True, th["ink"], indent=0)
        ws.row_dimensions[r].height = 30
        r += 1
        sub = sh.get("subtitle")
        meta = []
        if self.spec.get("source"):
            meta.append("Fonte: " + self.spec["source"])
        meta.append("Atualizado em " + dt.date.today().strftime("%d/%m/%Y"))
        if sub:
            self.put(ws, r, C1, W, sub, 10, False, th["muted"], indent=0)
            r += 1
        self.put(ws, r, C1, W, " · ".join(meta), 8, False, th["muted"], indent=0)
        r += 2
        ws.row_dimensions[r - 1].height = 8
        # ---- cartões de KPI ----
        kp = sh.get("kpis", [])[:12]
        per_row = int(sh.get("kpis_per_row") or (len(kp) if len(kp) <= 4 else (3 if len(kp) in (5, 6, 9) else 4)))
        per_row = max(1, min(per_row, 6))
        units = 12 // per_row
        has_spark = any(k.get("spark") for k in kp)
        for i, k in enumerate(kp):
            if i and i % per_row == 0:
                r += 5 if has_spark else 4
            u = (i % per_row) * units
            c1, c2 = self.ucol(u), self.uend(u + units - 1)
            hi = k.get("highlight")
            acc = th["series"][0]
            self.card(ws, r, c1, r + (3 if has_spark else 2), c2, border=acc if hi else None)
            ws.row_dimensions[r].height = 20
            ws.row_dimensions[r + 1].height = 32
            ws.row_dimensions[r + 2].height = 18
            if has_spark:
                ws.row_dimensions[r + 3].height = 26
            ws.row_dimensions[r + (4 if has_spark else 3)].height = 9
            self.put(ws, r, c1, c2, str(k.get("label", "")).upper(), 8, True, th["muted"], valign="bottom")
            v = self.kpi_value(k)
            vc = self.put(ws, r + 1, c1, c2, v, k.get("size", 20 if units >= 3 else 16), True, acc if hi else th["ink"], fmt=numfmt(k.get("format", "decimal"), self.cur))
            if k.get("delta") is not None:
                dc_ = ws.cell(row=r + 2, column=c1, value=k["delta"])
                dfmt = k.get("delta_format", "percent")
                dc_.number_format = ('"▲ "0.0%;"▼ "0.0%;0.0%' if dfmt == "percent" else '"▲ "#,##0;"▼ "#,##0;0')
                dc_.alignment = Alignment(horizontal="left", vertical="top", indent=1)
                dc_.font = self.F(9, True, th["muted"])
                good_up = k.get("good", "up") == "up"
                ws.conditional_formatting.add(dc_.coordinate, CellIsRule(operator="greaterThan", formula=["0"], font=Font(color=th["pos"] if good_up else th["neg"], bold=True)))
                ws.conditional_formatting.add(dc_.coordinate, CellIsRule(operator="lessThan", formula=["0"], font=Font(color=th["neg"] if good_up else th["pos"], bold=True)))
                if units >= 2:
                    if k.get("compare"):
                        self.put(ws, r + 2, c1 + 1, c2, k["compare"], 8.5, False, th["muted"], valign="top")
                else:
                    pass
            elif k.get("note"):
                self.put(ws, r + 2, c1, c2, k["note"], 8.5, False, th["muted"], valign="top")
            if has_spark and k.get("spark"):
                sp = k["spark"]
                rng, T, L = self.resolve_range(sp)
                if T:
                    kind = (sp.get("type") if isinstance(sp, dict) else None) or "line"
                    self.spark_chart(ws, T, L, f"{get_column_letter(c1)}{r + 3}", (self.span_px(ws, c1, c2) * 0.97, self.rows_px(ws, r + 3, r + 3) * 0.95), th["series"][0], kind)
                else:
                    warnings.append(f"painel: minigráfico do KPI '{k.get('label')}' sem dados (use {{sheet, column}} de um resumo)")
            if k.get("icon"):
                p = self.icon_png(k["icon"], k.get("icon_color") or th["series"][i % len(th["series"])], 22)
                if p:
                    from openpyxl.drawing.image import Image as XImg
                    from openpyxl.drawing.spreadsheet_drawing import OneCellAnchor, AnchorMarker
                    from openpyxl.drawing.xdr import XDRPositiveSize2D
                    from openpyxl.utils.units import pixels_to_EMU
                    img = XImg(p)
                    img.width = img.height = 22
                    cw = self.span_px(ws, c2, c2)
                    img.anchor = OneCellAnchor(_from=AnchorMarker(col=c2 - 1, colOff=pixels_to_EMU(max(0, cw - 28)), row=r - 1, rowOff=pixels_to_EMU(4)),
                                               ext=XDRPositiveSize2D(pixels_to_EMU(22), pixels_to_EMU(22)))
                    ws.add_image(img)
        if kp:
            r += (5 if has_spark else 4)
        # ---- widgets ----
        widgets = list(sh.get("widgets", []))
        if sh.get("insight"):
            ins = sh["insight"]
            widgets.insert(0, {"type": "insight", "title": ins.get("label", "O que isso diz"), "text": ins.get("text"), "items": ins.get("items"), "span": 12})
        for ch in sh.get("charts", []):
            widgets.append({"type": "chart", "chart": ch, "title": ch.get("title"), "span": ch.get("span", 6)})
        row_units, row_ws = 0, []

        def flush(rws, r):
            if not rws:
                return r
            h = max(self.widget_rows(w) for w, _, _ in rws)
            for rr in range(r, r + h):
                ws.row_dimensions[rr].height = 16
            for w, u, s in rws:
                try:
                    self.widget(ws, w, r, r + h - 1, u, s)
                except Exception as e:
                    warnings.append(f"painel: widget {w.get('type')} '{w.get('title','')}': {e}")
            ws.row_dimensions[r + h].height = 9
            return r + h + 1

        for w in widgets:
            s = w.get("span", 12 if w.get("type") in ("table", "insight") else 6)
            s = {"full": 12, "half": 6, "third": 4, "quarter": 3, "two_thirds": 8}.get(s, s)
            s = max(3, min(12, int(s)))
            if row_units + s > 12:
                r = flush(row_ws, r)
                row_units, row_ws = 0, []
            w["_span"] = s
            row_ws.append((w, row_units, s))
            row_units += s
        r = flush(row_ws, r)
        # fundo do tema em toda a área (mais folga para quem rola)
        for rr in range(1, r + 25):
            for cc in range(1, W + 12):
                cell = ws.cell(row=rr, column=cc)
                if cell.fill is None or cell.fill.fgColor is None or cell.fill.fill_type is None:
                    cell.fill = self.fill(th["bg"])
        ws.page_setup.orientation = "landscape"
        ws.page_setup.paperSize = 9
        ws.sheet_properties.pageSetUpPr.fitToPage = True
        ws.page_setup.fitToWidth = 1
        ws.page_setup.fitToHeight = 1
        ws.print_area = f"A1:{get_column_letter(W + 1)}{r}"
        ws.print_options.horizontalCentered = True
        self.dash = (ws, r, name)
        self.index.insert(0, (name, sh.get("description") or "Painel com os números principais"))

    def widget_rows(self, w):
        t = w.get("type", "chart")
        if t == "chart":
            return int(w.get("rows", 16))
        if t == "ranking":
            return 2 + 2 * int(w.get("top", 6)) + 1
        if t == "funnel":
            return 2 + 2 * len(w.get("steps", [])) + (2 if w.get("note") else 1)
        if t == "table":
            T = self.tables.get(w.get("sheet"))
            n = min(int(w.get("top", 10)), (T["last"] - T["first"] + 1) if T else 10)
            return 4 + n
        if t == "insight":
            items = w.get("items") or ([w["text"]] if w.get("text") else [""])
            px = w.get("_span", 12) * 87 - 40
            return 2 + sum(max(1, -(-len(str(it.get("text", "") if isinstance(it, dict) else it)) * 6 // max(px, 100))) for it in items)
        if t == "stat":
            return 6
        return 12

    def widget(self, ws, w, r1, r2, u, s):
        th = self.th
        t = w.get("type", "chart")
        c1, c2 = self.ucol(u), self.uend(u + s - 1)
        self.card(ws, r1, c1, r2, c2)
        ws.row_dimensions[r1].height = 22
        title = w.get("title") or (w.get("chart") or {}).get("title") or ""
        self.put(ws, r1, c1, c2 - (2 if w.get("note") else 0), title, 11, True, th["ink"], valign="bottom")
        if w.get("note"):
            self.put(ws, r1, c2 - 1, c2, w["note"], 8, True, th["muted"], align="right", valign="bottom")
        if w.get("subtitle"):
            self.put(ws, r1 + 1, c1, c2, w["subtitle"], 8.5, False, th["muted"], valign="top")
        top = r1 + 2
        if t == "chart":
            ch = dict(w.get("chart") or {k: v for k, v in w.items() if k not in ("type", "title", "span", "rows", "subtitle", "note")})
            ch["title"] = None
            kind = ch.get("type", "column")
            # versão em células embaixo do gráfico: o gráfico (opaco) cobre no Excel e no LibreOffice;
            # visualizadores que não desenham gráficos (prévias, web, celular) mostram estas barras
            if self.spec.get("cell_fallback", True):
                try:
                    pie = kind in ("doughnut", "pie") and s >= 5 and w.get("legend", True)
                    fc2 = self.uend(u + max(2, int(round(s * 0.55))) - 1) if pie else c2
                    self.cell_chart(ws, ch, top, c1, fc2, r2 - 1, share=kind in ("doughnut", "pie"))
                except Exception as e:
                    warnings.append(f"versão em células do gráfico '{title}': {e}")
            if kind in ("doughnut", "pie") and s >= 5 and w.get("legend", True):
                cw = max(2, int(round(s * 0.55)))
                self.chart(ws, ch, f"{get_column_letter(c1)}{top}", theme=th,
                           size=(self.span_px(ws, c1, self.uend(u + cw - 1)), self.rows_px(ws, top, r2 - 1)), legend=False)
                self.donut_legend(ws, ch, top, self.ucol(u + cw), c2, r2)
            else:
                self.chart(ws, ch, f"{get_column_letter(c1)}{top}", theme=th, size=(self.span_px(ws, c1, c2), self.rows_px(ws, top, r2 - 1)))
        elif t == "ranking":
            self.ranking(ws, w, top, c1, c2)
        elif t == "funnel":
            self.funnel(ws, w, top, c1, c2)
        elif t == "table":
            self.mini_table(ws, w, top, u, s)
        elif t == "insight":
            items = w.get("items") or ([w["text"]] if w.get("text") else [])
            rr = top - (1 if not w.get("subtitle") else 0)
            for it in items:
                tone = it.get("tone", "info") if isinstance(it, dict) else "info"
                txt = re.sub(r"\*\*|==|[{}]", "", it.get("text", "") if isinstance(it, dict) else str(it))
                mark, colr = {"pos": ("▲", th["pos"]), "neg": ("▼", th["neg"]), "warn": ("●", "F2A93B")}.get(tone, ("●", th["series"][0]))
                h = self.text_rows(ws, txt, c1, c2)
                from openpyxl.cell.rich_text import CellRichText, TextBlock
                from openpyxl.cell.text import InlineFont
                cell = self.put(ws, rr, c1, c2, None, 10, False, th["ink"], wrap=h > 1, valign="top", r2=rr + h - 1)
                cell.value = CellRichText(TextBlock(InlineFont(rFont=self.font, sz=9, b=True, color=colr), mark + "  "),
                                          TextBlock(InlineFont(rFont=self.font, sz=10, color=th["ink"]), txt))
                rr += h
        else:
            warnings.append(f"painel: tipo de widget '{t}' não existe (chart, ranking, funnel, table, insight)")

    def text_rows(self, ws, txt, c1, c2):
        px = self.span_px(ws, c1, c2)
        return max(1, -(-len(txt) * 6 // max(px - 10, 60)))

    def bar_formula(self, val_ref, max_expr, chars):
        return f'=IFERROR(REPT("█",MAX(0,ROUND({val_ref}/{max_expr}*{chars},0))),"")'

    def ranking(self, ws, w, top, c1, c2):
        th = self.th
        T = self.tables.get(w.get("sheet")) or next((t for t in self.tables.values() if w.get("value") in t["cols"] and t.get("table") is None), None)
        if not T or w.get("value") not in T["cols"]:
            warnings.append(f"ranking '{w.get('title','')}': indique sheet (um resumo) e value (coluna)")
            return
        n = min(int(w.get("top", 6)), T["last"] - T["first"] + 1)
        sq = qsheet(T["ws"].title)
        L = T["cols"][w["value"]]
        LL = T["cols"].get(w.get("label")) or "A"
        fmt = numfmt(w.get("format") or next((c.get("format") for c in T["colspec"] if c.get("header") == w["value"]), "decimal"), self.cur)
        chars = max(8, int(self.span_px(ws, c1, c2) * 0.92 / 6.2))
        mx = f"MAX({sq}!${L}${T['first']}:${L}${T['first'] + n - 1})"
        for i in range(n):
            rr = top + 2 * i
            src = T["first"] + i
            self.put(ws, rr, c1, c2 - 3, f"={sq}!${LL}${src}", 9.5, i == 0, th["ink"], valign="bottom")
            self.put(ws, rr, c2 - 2, c2, f"={sq}!${L}${src}", 9.5, True, th["ink"], align="right", fmt=fmt, valign="bottom")
            colr = th["series"][0] if (i == 0 or not w.get("highlight_top", True)) else mix(th["series"][0], th["card"], 0.45)
            bc = self.put(ws, rr + 1, c1, c2, self.bar_formula(f"{sq}!${L}${src}", mx, chars), 6, False, colr, valign="top")
            ws.row_dimensions[rr + 1].height = 12

    def funnel(self, ws, w, top, c1, c2):
        th = self.th
        steps = w.get("steps", [])
        fmt = numfmt(w.get("format", "integer"), self.cur)
        chars = max(8, int(self.span_px(ws, c1, c2 - 4) * 0.92 / 6.2))
        vcol = c2 - 3
        first_ref = None
        for i, st in enumerate(steps):
            rr = top + 2 * i
            v = st.get("formula") or st.get("value")
            if v is None and st.get("column"):
                v = self.kpi_value(st)
            self.put(ws, rr, c1, vcol - 1, st.get("label", ""), 9.5, False, th["ink"], valign="bottom")
            vc = self.put(ws, rr, vcol, vcol + 1, v, 9.5, True, th["ink"], align="right", fmt=fmt, valign="bottom")
            ref = vc.coordinate
            if first_ref is None:
                first_ref = ref
                self.put(ws, rr, c2 - 1, c2, "–", 8.5, False, th["muted"], align="right", valign="bottom")
            else:
                self.put(ws, rr, c2 - 1, c2, f"=IFERROR({ref}/{prev},0)", 8.5, False, th["muted"], align="right", fmt="0.0%", valign="bottom")
            last = i == len(steps) - 1
            self.put(ws, rr + 1, c1, c2 - 4, self.bar_formula(ref, first_ref, chars), 6, False, th["series"][1 if last and len(th["series"]) > 1 and w.get("highlight_last", True) else 0], valign="top")
            ws.row_dimensions[rr + 1].height = 12
            prev = ref
        if w.get("note"):
            pass
        self.put(ws, top + 2 * len(steps), c1, c2, w.get("footer", "Cada etapa mostra a % em relação à etapa anterior."), 8, False, th["muted"], valign="top")

    def cell_chart(self, ws, ch, top, c1, c2, rlast, share=False):
        th = self.th
        T = self.tables.get(ch.get("sheet"))
        if not T:
            return
        cat = ch.get("categories") or T["colspec"][0]["header"]
        val = ch.get("values") or [T["colspec"][1]["header"]]
        val = val[0] if isinstance(val, list) else val
        if cat not in T["cols"] or val not in T["cols"]:
            return
        total = T["last"] - T["first"] + 1
        if ch.get("top"):
            total = min(total, int(ch["top"]))
        room = rlast - top + 1
        n = min(total, room)
        if n <= 0:
            return
        is_month = next((c.get("format") for c in T["colspec"] if c.get("header") == cat), None) == "month"
        first = T["first"] + (total - n if is_month else 0)  # série no tempo: mostra os últimos meses
        sq = qsheet(T["ws"].title)
        L, LC = T["cols"][val], T["cols"][cat]
        rng = f"{sq}!${L}${first}:${L}${first + n - 1}"
        fmt = next((c.get("format") for c in T["colspec"] if c.get("header") == val), None)
        vm = (T.get("vmax") or {}).get(val, 0)
        if share:
            vfmt = "0.0%"
        elif fmt in ("currency", "currency0"):
            vfmt = f'"{self.cur} "0.0,,"M"' if vm >= 1e6 else (f'"{self.cur} "0,"k"' if vm >= 1e4 else numfmt(fmt, self.cur))
        else:
            vfmt = numfmt(fmt or "decimal", self.cur)
        lab_end = c1 + 2
        val_start = c2 + 1 if share else c2 - 2  # na pizza os % já estão na legenda ao lado
        bar_end = c2 - 2 if share else val_start - 1
        # longe das bordas: o gráfico tem ~94% da largura do cartão e precisa cobrir tudo
        chars = max(6, int(self.span_px(ws, lab_end + 1, bar_end) * 0.85 / 6.2))
        rr = top + max(0, (room - n) // 2)
        for i in range(n):
            src = first + i
            self.put(ws, rr + i, c1, lab_end, f"={sq}!${LC}${src}", 8.5, False, th["muted"], fmt="mmm/yy" if is_month else None)
            colr = th["series"][i % len(th["series"])] if share else th["series"][0]
            self.put(ws, rr + i, lab_end + 1, bar_end, self.bar_formula(f"{sq}!${L}${src}", f"MAX({rng})", chars), 7, False, colr, indent=0)
            if not share:
                vc = self.put(ws, rr + i, val_start, c2, f"={sq}!${L}${src}", 8.5, True, th["ink"], align="right", fmt=vfmt)
                vc.alignment = Alignment(horizontal="right", vertical="center", indent=3)

    def donut_legend(self, ws, ch, top, c1, c2, r2):
        th = self.th
        T = self.tables.get(ch.get("sheet"))
        if not T:
            return
        cat = ch.get("categories") or T["colspec"][0]["header"]
        val = (ch.get("values") or [T["colspec"][1]["header"]])
        val = val[0] if isinstance(val, list) else val
        if cat not in T["cols"] or val not in T["cols"]:
            return
        n = min(T["last"] - T["first"] + 1, int(ch.get("top", 6)), r2 - top)
        sq = qsheet(T["ws"].title)
        L, LC = T["cols"][val], T["cols"][cat]
        tot = f"SUM({sq}!${L}${T['first']}:${L}${T['first'] + n - 1})"
        rr = top + max(0, (r2 - top - n) // 2 - 1)
        for i in range(n):
            src = T["first"] + i
            self.put(ws, rr + i, c1, c1, "●", 10, True, th["series"][i % len(th["series"])], align="right", indent=0)
            self.put(ws, rr + i, c1 + 1, c2 - 2, f"={sq}!${LC}${src}", 9.5, False, th["ink"], indent=0)
            self.put(ws, rr + i, c2 - 1, c2, f"=IFERROR({sq}!${L}${src}/{tot},0)", 9.5, True, th["ink"], align="right", fmt="0.0%")

    def mini_table(self, ws, w, top, u, s):
        th = self.th
        T = self.tables.get(w.get("sheet"))
        if not T:
            warnings.append(f"tabela do painel '{w.get('title','')}': aba '{w.get('sheet')}' não existe")
            return
        heads = w.get("columns") or [c["header"] for c in T["colspec"]]
        heads = [h for h in heads if h in T["cols"]][:s]
        n = min(int(w.get("top", 10)), T["last"] - T["first"] + 1)
        # unidades por coluna: a primeira ganha o que sobrar
        k = len(heads)
        widths = [1] * k
        left = s - k
        j = 0
        while left > 0:
            widths[j % k] += 1
            left -= 1
            j += 1
        sq = qsheet(T["ws"].title)
        fmts = {c["header"]: c.get("format") for c in T["colspec"]}
        uu = u
        spans = []
        for wd in widths:
            spans.append((self.ucol(uu), self.uend(uu + wd - 1)))
            uu += wd
        hr = top - (0 if w.get("subtitle") else 1)
        s_b = Side(style="thin", color=th["border"])
        for j, h in enumerate(heads):
            a, b = spans[j]
            cell = self.put(ws, hr, a, b, str(h).upper(), 7.5, True, th["muted"], align="left" if j == 0 else "right", valign="bottom")
            for c in range(a, b + 1 + (1 if j < k - 1 else 0)):
                ws.cell(row=hr, column=c).border = Border(bottom=s_b)
        for i in range(n):
            rr = hr + 1 + i
            src = T["first"] + i
            if i % 2 == 1:
                self.paint(ws, rr, spans[0][0], rr, spans[-1][1], th["band"])
            for j, h in enumerate(heads):
                a, b = spans[j]
                f = fmts.get(h)
                fm = numfmt(f, self.cur) if f else None
                if f in ("currency", "currency0") and widths[j] == 1:
                    vm = (T.get("vmax") or {}).get(h, 0)
                    fm = f'"{self.cur} "0.0,,"M"' if vm >= 1e6 else (f'"{self.cur} "0,"k"' if vm >= 1e4 else fm)
                cell = self.put(ws, rr, a, b, f"={sq}!${T['cols'][h]}${src}", 9.5, j == 0, th["ink"], align="left" if j == 0 else "right", fmt=fm)
                if f in ("delta", "delta_pct"):
                    ws.conditional_formatting.add(cell.coordinate, CellIsRule(operator="greaterThan", formula=["0"], font=Font(color=th["pos"], bold=True)))
                    ws.conditional_formatting.add(cell.coordinate, CellIsRule(operator="lessThan", formula=["0"], font=Font(color=th["neg"], bold=True)))

    def txt(self, color, sz=800, bold=False):
        from openpyxl.chart.text import RichText
        from openpyxl.drawing.text import CharacterProperties, Paragraph, ParagraphProperties, Font as DFont
        cp = CharacterProperties(sz=sz, b=bold, solidFill=color, latin=DFont(typeface=self.font))
        return RichText(p=[Paragraph(pPr=ParagraphProperties(defRPr=cp), endParaRPr=cp)])

    def chart(self, ws, ch, default_anchor="H5", theme=None, size=None, legend=True):
        from openpyxl.chart import AreaChart
        from openpyxl.chart.series import DataPoint
        from openpyxl.drawing.line import LineProperties
        from openpyxl.utils import column_index_from_string as cis
        th = theme or dict(THEMES["claro"], series=[self.c["a"], mix(self.c["a"], "FFFFFF", 0.45), self.c["b"], self.c["c"], self.c["dark"], "9AA3B2"], pos=POS, neg=NEG)
        sheet = ch.get("sheet")
        T = self.tables.get(sheet) if sheet else None
        if T is None:
            T = next((t for t in self.tables.values() if ch.get("categories") in t["cols"]), None)
        if T is None:
            warnings.append(f"gráfico '{ch.get('title','')}': não achei os dados (indique sheet, categories e values)")
            return
        tws = T["ws"]
        kind = ch.get("type", "column")
        # compatibilidade: área e rosca não aparecem em vários visualizadores (prévias de arquivo,
        # leitores web e de celular). Por padrão usa linha e pizza, que todos desenham.
        if self.spec.get("compat", True) and not ch.get("compat") is False:
            kind = {"area": "line", "doughnut": "pie"}.get(kind, kind)
        cat = ch.get("categories") or T["colspec"][0]["header"]
        vals = ch.get("values") or [T["colspec"][1]["header"]]
        vals = [vals] if isinstance(vals, str) else vals
        if cat not in T["cols"] or not all(v in T["cols"] for v in vals):
            warnings.append(f"gráfico '{ch.get('title','')}': coluna não existe em {tws.title}")
            return
        first, last = T["first"], T["last"]
        if ch.get("top"):
            last = min(last, first + int(ch["top"]) - 1)
        if kind in ("pie", "doughnut") and last - first + 1 > 6:
            warnings.append(f"gráfico '{ch.get('title','')}': {last-first+1} fatias; use barras ou top=6")
            last = first + 5
        C = {"bar": BarChart, "column": BarChart, "stacked": BarChart, "line": LineChart, "area": AreaChart, "pie": PieChart, "doughnut": DoughnutChart}.get(kind, BarChart)
        chart = C()
        if kind == "bar":
            chart.type = "bar"
        elif kind in ("column", "stacked"):
            chart.type = "col"
        if kind == "stacked":
            chart.grouping, chart.overlap = "stacked", 100
        cats = Reference(tws, min_col=cis(T["cols"][cat]), min_row=first, max_row=last)
        for v in vals:
            chart.add_data(Reference(tws, min_col=cis(T["cols"][v]), min_row=T["header_row"], max_row=last), titles_from_data=True)
        chart.set_categories(cats)
        pal = th["series"]
        in_card = theme is not None
        chart.title = None if in_card else ch.get("title")
        chart.roundedCorners = False
        if size:
            # a régua de colunas varia entre Excel e LibreOffice: folga de ~6% para não vazar do cartão
            chart.width, chart.height = size[0] * 0.94 / 37.8, size[1] * 0.93 / 37.8
        else:
            chart.width, chart.height = ch.get("width", 16), ch.get("height", 8.5)
        # fundo e moldura
        chart.graphical_properties = GraphicalProperties(solidFill=th["card"])
        chart.graphical_properties.line.noFill = True if in_card else False
        if not in_card:
            chart.graphical_properties.line.solidFill = LINE
        chart.plot_area.graphicalProperties = GraphicalProperties(noFill=True)
        fmt = next((c.get("format") for c in T["colspec"] if c.get("header") == vals[0]), None)
        vm = (T.get("vmax") or {}).get(vals[0], 0)
        cur = f'"{self.cur} "' if fmt in ("currency", "currency0") else ""
        if fmt in ("percent", "percent2"):
            axfmt = lblfmt = "0%"
        elif vm >= 1e6:
            axfmt, lblfmt = cur + '0.0,,"M"', cur + '0.00,,"M"'
        elif vm >= 1e4:
            axfmt, lblfmt = cur + '0,"k"', cur + '0,"k"'
        else:
            axfmt = lblfmt = numfmt(fmt or "decimal", self.cur).split(";")[0]
        n = last - first + 1
        if kind in ("pie", "doughnut"):
            s = chart.series[0]
            for i in range(n):
                pt = DataPoint(idx=i)
                pt.graphicalProperties.solidFill = pal[i % len(pal)]
                pt.graphicalProperties.line.solidFill = th["card"]
                s.dPt.append(pt)
            if not in_card or not legend:
                pass
            chart.dataLabels = DataLabelList()
            chart.dataLabels.showPercent = not in_card or legend
            chart.dataLabels.showVal = chart.dataLabels.showCatName = chart.dataLabels.showSerName = chart.dataLabels.showLegendKey = False
            chart.dataLabels.txPr = self.txt("FFFFFF", 800, True)
            if kind == "doughnut":
                chart.holeSize = 62
            if in_card and not legend:
                chart.dataLabels = None  # a legenda com % fica nas células ao lado
            # área de desenho fixa: alguns programas desenham a pizza maior que o gráfico e ela vaza
            from openpyxl.chart.layout import Layout, ManualLayout
            chart.plot_area.layout = Layout(manualLayout=ManualLayout(x=0.08, y=0.08, w=0.84, h=0.84, xMode="edge", yMode="edge"))
        else:
            hl = ch.get("highlight")
            for i, s in enumerate(chart.series):
                col = pal[i % len(pal)]
                if kind == "line":
                    s.graphicalProperties.line.solidFill = col
                    s.graphicalProperties.line.width = 28000 if i == 0 else 19000
                    if i > 0 and ch.get("dashed_others", len(vals) == 2):
                        s.graphicalProperties.line.prstDash = "sysDash"
                    s.smooth = bool(ch.get("smooth", False))
                    s.marker.symbol = "none"
                elif kind == "area":
                    s.graphicalProperties.solidFill = mix(col, th["card"], 0.72 if i == 0 else 0.85)
                    s.graphicalProperties.line.solidFill = col
                    s.graphicalProperties.line.width = 25000
                else:
                    s.graphicalProperties.solidFill = col if not hl else mix(col, th["card"], 0.55)
                    s.graphicalProperties.line.noFill = True
                    if hl and i == 0:
                        vv = [self.row_value(T, r, vals[0]) for r in T["rows"][:n]]
                        idx = {"last": n - 1, "first": 0, "max": vv.index(max(vv)) if vv else 0, "min": vv.index(min(vv)) if vv else 0}.get(str(hl), int(hl) if str(hl).isdigit() else n - 1)
                        pt = DataPoint(idx=idx)
                        pt.graphicalProperties.solidFill = col
                        pt.graphicalProperties.line.noFill = True
                        s.dPt.append(pt)
            if kind in ("bar", "column", "stacked"):
                chart.gapWidth = ch.get("gap", 55 if n <= 8 else 35)
            chart.x_axis.delete = False
            chart.y_axis.delete = bool(kind == "bar" and len(vals) == 1 and ch.get("labels", True))
            chart.x_axis.majorTickMark = chart.y_axis.majorTickMark = "none"
            chart.x_axis.txPr = self.txt(th["muted"], 800)
            chart.y_axis.txPr = self.txt(th["muted"], 800)
            chart.x_axis.spPr = GraphicalProperties(ln=LineProperties(solidFill=th["grid"]))
            chart.y_axis.spPr = GraphicalProperties(ln=LineProperties(noFill=True))
            if kind == "bar" and chart.y_axis.delete:
                chart.y_axis.majorGridlines = None
            else:
                chart.y_axis.majorGridlines.spPr = GraphicalProperties(ln=LineProperties(solidFill=th["grid"], prstDash="sysDash" if th["dark"] else "solid", w=6350))
            from openpyxl.chart.data_source import NumFmt
            chart.y_axis.numFmt = NumFmt(formatCode=axfmt, sourceLinked=False)
            if kind in ("area", "column", "bar", "stacked") or ch.get("zero"):
                chart.y_axis.scaling.min = 0
            if T["colspec"][0].get("format") == "month" and T["cols"].get(cat) == "A":
                chart.x_axis.numFmt = NumFmt(formatCode="mmm", sourceLinked=False)
            if kind in ("bar", "column") and len(vals) == 1 and ch.get("labels", kind == "bar" or n <= 12):
                chart.dataLabels = DataLabelList()
                chart.dataLabels.showVal = True
                chart.dataLabels.showCatName = chart.dataLabels.showSerName = chart.dataLabels.showLegendKey = chart.dataLabels.showPercent = False
                chart.dataLabels.numFmt = lblfmt
                chart.dataLabels.position = "outEnd"
                chart.dataLabels.txPr = self.txt(th["ink"] if in_card else INK2, 800, False)
            if kind == "bar":
                chart.x_axis.scaling.orientation = "maxMin"
                chart.x_axis.spPr = GraphicalProperties(ln=LineProperties(noFill=True))
        if chart.legend is not None:
            if (len(vals) == 1 and kind not in ("pie", "doughnut")) or not legend:
                chart.legend = None
            else:
                chart.legend.position = ch.get("legend", "t" if in_card else "b")
                chart.legend.overlay = False
                chart.legend.txPr = self.txt(th["muted"], 800)
        ws.add_chart(chart, ch.get("anchor", default_anchor))
        return chart

    def spark_chart(self, ws, T, L, anchor, size, color, kind="line"):
        from openpyxl.utils import column_index_from_string as cis
        c = BarChart() if kind == "column" else LineChart()
        if kind == "column":
            c.type = "col"
            c.gapWidth = 40
        c.add_data(Reference(T["ws"], min_col=cis(L), min_row=T["first"], max_row=T["last"]), titles_from_data=False)
        s = c.series[0]
        if kind == "column":
            s.graphicalProperties.solidFill = color
            s.graphicalProperties.line.noFill = True
        else:
            s.graphicalProperties.line.solidFill = color
            s.graphicalProperties.line.width = 22000
            s.marker.symbol = "none"
            s.smooth = False
        c.legend = None
        c.title = None
        c.x_axis.delete = True
        c.y_axis.delete = True
        c.y_axis.majorGridlines = None
        c.graphical_properties = GraphicalProperties(noFill=True)
        c.graphical_properties.line.noFill = True
        c.plot_area.graphicalProperties = GraphicalProperties(noFill=True)
        from openpyxl.chart.layout import Layout, ManualLayout
        c.plot_area.layout = Layout(manualLayout=ManualLayout(x=0.0, y=0.05, w=1.0, h=0.9, xMode="edge", yMode="edge"))
        c.width, c.height = size[0] / 37.8, size[1] / 37.8
        ws.add_chart(c, anchor)

    # ---------- minigráficos (sparklines): openpyxl não grava, injetamos no XML ----------
    def write_sparklines(self, path):
        import shutil
        import zipfile
        if not any(self.sparks.values()):
            return
        idx = {ws.title: i + 1 for i, ws in enumerate(self.wb.worksheets)}
        tmp = path + ".tmp"
        with zipfile.ZipFile(path) as zin, zipfile.ZipFile(tmp, "w", zipfile.ZIP_DEFLATED) as zout:
            for item in zin.infolist():
                data = zin.read(item.filename)
                for title, sps in self.sparks.items():
                    if sps and item.filename == f"xl/worksheets/sheet{idx.get(title)}.xml":
                        groups = []
                        for sp in sps:
                            col = "FF" + sp["color"]
                            th = sp["th"]
                            kind = ' type="column"' if sp["type"] == "column" else ""
                            groups.append(
                                f'<x14:sparklineGroup{kind} displayEmptyCellsAs="gap" lineWeight="1.75" markers="0" last="1">'
                                f'<x14:colorSeries rgb="{col}"/><x14:colorNegative rgb="FF{th["neg"]}"/><x14:colorAxis rgb="FF000000"/>'
                                f'<x14:colorMarkers rgb="{col}"/><x14:colorFirst rgb="{col}"/><x14:colorLast rgb="{col}"/>'
                                f'<x14:colorHigh rgb="{col}"/><x14:colorLow rgb="{col}"/>'
                                f'<x14:sparklines><x14:sparkline><xm:f>{sp["f"].replace("$", "").replace("&", "&amp;")}</xm:f><xm:sqref>{sp["at"]}</xm:sqref></x14:sparkline></x14:sparklines>'
                                f'</x14:sparklineGroup>')
                        ext = ('<extLst><ext uri="{05C60535-1F16-4fd2-B633-F4F36F0B64E0}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main">'
                               '<x14:sparklineGroups xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main">' + "".join(groups) +
                               '</x14:sparklineGroups></ext></extLst>')
                        txt = data.decode("utf-8")
                        txt = txt.replace("</worksheet>", ext + "</worksheet>")
                        data = txt.encode("utf-8")
                zout.writestr(item, data)
        shutil.move(tmp, path)

    def about_sheet(self):
        ws = self.wb.create_sheet(safe_sheet("Sobre", self.used))
        self.head(ws, "Sobre esta planilha", self.spec.get("purpose") or self.spec.get("title", ""))
        r = 5
        ws.cell(row=r, column=1, value="ABAS").font = self.F(8.5, True, self.c["b"])
        r += 1
        for nm, desc in self.index:
            ws.cell(row=r, column=1, value=nm).font = self.F(10, True)
            ws.cell(row=r, column=2, value=desc).font = self.F(10, False, INK2)
            r += 1
        r += 1
        ws.cell(row=r, column=1, value="LEGENDA").font = self.F(8.5, True, self.c["b"])
        r += 1
        for txt, font, fillc in (("Entrada (pode alterar)", self.F(10, False, INPUT_FONT), INPUT_FILL), ("Fórmula (não altere)", self.F(10), None), ("Ligação com outra aba", self.F(10, False, LINK_FONT), None)):
            c_ = ws.cell(row=r, column=1, value=txt)
            c_.font = font
            if fillc:
                c_.fill = self.fill(fillc)
            r += 1
        r += 1
        for lab, key in (("FONTE", "source"), ("PERÍODO", "period"), ("PREMISSAS E OBSERVAÇÕES", "notes")):
            v = self.spec.get(key)
            if not v:
                continue
            ws.cell(row=r, column=1, value=lab).font = self.F(8.5, True, self.c["b"])
            r += 1
            for line in (v if isinstance(v, list) else [v]):
                ws.cell(row=r, column=1, value=line).font = self.F(10, False, INK)
                r += 1
            r += 1
        if self.big_note:
            ws.cell(row=r, column=1, value="IMPRESSÃO").font = self.F(8.5, True, self.c["b"])
            ws.cell(row=r + 1, column=1, value="Nas bases grandes a área de impressão cobre as primeiras 200 linhas; o arquivo tem todas. Ajuste em Layout da Página › Área de Impressão.").font = self.F(10, False, INK2)
        ws.column_dimensions["A"].width = 30
        ws.column_dimensions["B"].width = 80

    def build(self, out):
        sheets = self.spec.get("sheets", [])
        order = sorted(sheets, key=lambda s: {"inputs": 0, "premissas": 0, "data": 1, "dados": 1, "summary": 2, "resumo": 2, "dashboard": 3, "painel": 3}.get(s.get("type", "data"), 1))
        dash = None
        errors = []
        for sh in order:
            t = sh.get("type", "data")
            try:
                if t in ("inputs", "premissas"):
                    self.inputs_sheet(sh)
                elif t in ("summary", "resumo"):
                    self.summary_sheet(sh)
                elif t in ("dashboard", "painel"):
                    dash = sh
                else:
                    self.data_sheet(sh)
            except Exception as e:
                msg = f"aba {sh.get('name', t)}: {e}"
                errors.append(msg)
                warnings.append(msg)
        if errors:
            raise ValueError("não gerei as abas pedidas; o arquivo NÃO foi salvo: " + " | ".join(errors))
        if dash:
            avail = {ws.title for ws in self.wb.worksheets}
            missing = []
            for w in (dash.get("widgets") or []):
                w = w or {}
                ch = w.get("chart") or {}
                refs = []
                if w.get("type") == "chart":
                    refs.append(ch.get("sheet"))
                elif w.get("type") in ("ranking", "table"):
                    refs.append(w.get("sheet"))
                refs.append(w.get("sheet"))
                for r in refs:
                    if r and r not in avail:
                        missing.append(r)
                    elif w.get("type") == "chart" and not ch.get("sheet"):
                        missing.append("(gráfico sem sheet)")
            for k in (dash.get("kpis") or []):
                if k.get("sheet") and k["sheet"] not in avail:
                    missing.append(k["sheet"])
                sp = k.get("spark") or {}
                if sp.get("sheet") and sp["sheet"] not in avail:
                    missing.append(sp["sheet"])
            if missing:
                raise ValueError(
                    "o painel aponta para abas que não existem no arquivo: "
                    + ", ".join(sorted(set(str(x) for x in missing)))
                    + ". Inclua essas abas de dados/resumo no mesmo spec; um painel sozinho não cria dados."
                )
            chart_bad = []
            for w in (dash.get("widgets") or []):
                w = w or {}
                if w.get("type") != "chart":
                    if w.get("type") in ("ranking", "table"):
                        wsh = w.get("sheet")
                        if not wsh or wsh not in self.tables:
                            chart_bad.append(f"widget '{w.get('title', w.get('type'))}': a aba '{wsh}' não é uma tabela de dados/resumo")
                    continue
                ch = w.get("chart") or {}
                label = w.get("title") or ch.get("title") or "gráfico"
                sh = ch.get("sheet")
                T = self.tables.get(sh)
                if not sh or T is None:
                    chart_bad.append(f"'{label}': a aba '{sh}' não é uma tabela de dados/resumo")
                    continue
                specs = T.get("colspec") or []
                cat = ch.get("categories") or (specs[0].get("header") if specs else None)
                vals = ch.get("values") or ([specs[1].get("header")] if len(specs) > 1 else [])
                if isinstance(vals, str):
                    vals = [vals]
                if not cat or cat not in T["cols"]:
                    chart_bad.append(f"'{label}': a coluna de categorias '{cat}' não existe em {sh}")
                bad = [v for v in vals if v not in T["cols"]]
                if bad:
                    chart_bad.append(f"'{label}': as colunas de valores {bad} não existem em {sh}")
                if T.get("first", 1) > T.get("last", 0):
                    chart_bad.append(f"'{label}': a aba {sh} está sem linhas")
            for k in (dash.get("kpis") or []):
                wsh = k.get("sheet")
                if wsh:
                    T = self.tables.get(wsh)
                    if T is None:
                        chart_bad.append(f"KPI '{k.get('label', '')}': a aba '{wsh}' não é uma tabela de dados/resumo")
                    elif k.get("column") and k["column"] not in T["cols"]:
                        chart_bad.append(f"KPI '{k.get('label', '')}': a coluna '{k['column']}' não existe em {wsh}")
                sp = k.get("spark") or {}
                if sp.get("sheet"):
                    T = self.tables.get(sp["sheet"])
                    if T is None:
                        chart_bad.append(f"KPI '{k.get('label', '')}': minigráfico aponta para aba inexistente '{sp['sheet']}'")
                    elif sp.get("column") and sp["column"] not in T["cols"]:
                        chart_bad.append(f"KPI '{k.get('label', '')}': coluna '{sp['column']}' do minigráfico não existe em {sp['sheet']}")
            if chart_bad:
                raise ValueError(
                    "o painel tem referências sem dados: " + " | ".join(chart_bad)
                    + ". Corrija sheet/categories/values para apontar para uma aba e colunas existentes."
                )
            try:
                self.dashboard_sheet(dash)
            except Exception as e:
                raise ValueError(f"painel: {e}") from e
        # ordem das abas: painel, resumos, dados, premissas
        if self.spec.get("about", len(sheets) >= 2):
            self.about_sheet()
        if not self.wb.worksheets:
            raise ValueError("nenhuma aba criada")
        # ordem: painel, resumos, dados, premissas, sobre
        role = {}
        for ws in self.wb.worksheets:
            role[ws.title] = 9
        if self.dash:
            role[self.dash[2]] = 0
        for nm, t in self.tables.items():
            role[nm] = 1 if t.get("table") is None else 2
        for ws in self.wb.worksheets:
            if ws.title.lower().startswith("premissas") or any(v.startswith(ws.title + "!") for v in self.names.values()):
                role[ws.title] = 3
        pos = {id(w): i for i, w in enumerate(self.wb._sheets)}
        self.wb._sheets.sort(key=lambda w: (role.get(w.title, 9), pos[id(w)]))
        self.wb.active = 0
        self.wb.calculation.fullCalcOnLoad = True
        self.wb.save(out)
        if self.spec.get("cache_values", True):
            try:
                w = fill_cached_values(out, [ws.title for ws in self.wb.worksheets])
                if w:
                    warnings.append(w)
            except Exception as e:
                warnings.append(f"valores calculados não gravados ({e}); o Excel calcula ao abrir")


# ---------------- valores calculados gravados no arquivo ----------------
# O openpyxl grava só a fórmula. Excel e LibreOffice recalculam ao abrir, mas prévias de arquivo
# (Windows Explorer, celular, visualizadores web) mostram a célula e os gráficos vazios.
# Aqui o LibreOffice calcula uma cópia e os resultados entram no arquivo junto das fórmulas,
# inclusive nos dados guardados dos gráficos.
def find_soffice():
    import shutil
    p = os.environ.get("IAM_SOFFICE")
    if p and os.path.exists(p):
        return p
    for n in ("soffice", "libreoffice"):
        q = shutil.which(n)
        if q:
            return q
    for q in (r"C:\Program Files\LibreOffice\program\soffice.exe", r"C:\Program Files (x86)\LibreOffice\program\soffice.exe",
              "/Applications/LibreOffice.app/Contents/MacOS/soffice"):
        if os.path.exists(q):
            return q
    return None


def recalc_copy(path, soffice):
    import pathlib
    import subprocess
    import tempfile
    tmp = tempfile.mkdtemp(prefix="iam_calc_")
    prof = os.path.join(tmp, "perfil")
    os.makedirs(os.path.join(prof, "user"), exist_ok=True)
    item = lambda k: (f'<item oor:path="/org.openoffice.Office.Calc/Formula/Load"><prop oor:name="{k}" oor:op="fuse"><value>0</value></prop></item>')
    open(os.path.join(prof, "user", "registrymodifications.xcu"), "w", encoding="utf-8").write(
        '<?xml version="1.0" encoding="UTF-8"?><oor:items xmlns:oor="http://openoffice.org/2001/registry" '
        'xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">'
        + item("OOXMLRecalcMode") + item("ODFRecalcMode") + "</oor:items>")
    out = os.path.join(tmp, "out")
    flags = 0x08000000 if os.name == "nt" else 0
    subprocess.run([soffice, "-env:UserInstallation=" + pathlib.Path(prof).as_uri(), "--headless", "--norestore",
                    "--convert-to", "xlsx", "--outdir", out, path],
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=240, creationflags=flags)
    f = os.path.join(out, os.path.basename(path))
    return f if os.path.exists(f) else None


MESES = ["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"]


def xml_esc(v):
    return str(v).replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def excel_num(v):
    if isinstance(v, bool):
        return "1" if v else "0"
    if isinstance(v, dt.datetime):
        d = v - dt.datetime(1899, 12, 30)
        return repr(d.days + d.seconds / 86400)
    if isinstance(v, dt.date):
        return str((v - dt.date(1899, 12, 30)).days)
    return repr(v) if isinstance(v, float) else str(v)


def fill_cached_values(path, wb_titles):
    import shutil
    import zipfile
    so = find_soffice()
    if not so:
        return "sem LibreOffice: os valores aparecem quando o Excel abrir (prévias de arquivo podem mostrar células vazias)"
    calc = recalc_copy(path, so)
    if not calc:
        return "não consegui calcular uma cópia no LibreOffice"
    import warnings as _w
    with _w.catch_warnings():
        _w.simplefilter("ignore")
        vals = load_workbook(calc, data_only=True)
    idx = {f"xl/worksheets/sheet{i + 1}.xml": t for i, t in enumerate(wb_titles)}
    cell_re = re.compile(r'<c r="([A-Z]+[0-9]+)"([^>]*)><f>(.*?)</f><v\s*/?>(?:</v>)?</c>', re.S)
    ref_re = re.compile(r"<(numRef|strRef)><f>(.*?)</f></\1>", re.S)
    errors = 0

    def cell_xml(ws, m):
        nonlocal errors
        ref, attrs, f = m.group(1), m.group(2), m.group(3)
        v = ws[ref].value
        if v is None:
            return m.group(0)
        if isinstance(v, str) and v.startswith("#") and v.rstrip("!?0/").upper() in ("#REF", "#DIV", "#VALUE", "#NAME", "#N/A", "#NUM", "#NULL"):
            errors += 1
            return f'<c r="{ref}"{attrs} t="e"><f>{f}</f><v>{xml_esc(v)}</v></c>'
        if isinstance(v, str):
            return f'<c r="{ref}"{attrs} t="str"><f>{f}</f><v>{xml_esc(v)}</v></c>'
        if isinstance(v, bool):
            return f'<c r="{ref}"{attrs} t="b"><f>{f}</f><v>{int(v)}</v></c>'
        return f'<c r="{ref}"{attrs}><f>{f}</f><v>{excel_num(v)}</v></c>'

    def range_values(ftxt):
        import html
        t = html.unescape(ftxt)
        if "!" not in t:
            return None
        sh, rg = t.rsplit("!", 1)
        sh = sh.strip("'").replace("''", "'")
        if sh not in vals.sheetnames:
            return None
        ws = vals[sh]
        rg = rg.replace("$", "")
        cells = ws[rg]
        if not isinstance(cells, tuple):
            cells = ((cells,),)
        elif cells and not isinstance(cells[0], tuple):
            cells = (cells,)
        return [c.value for row in cells for c in row]

    def ref_xml(m):
        kind, ftxt = m.group(1), m.group(2)
        vs = range_values(ftxt)
        if vs is None:
            return m.group(0)
        if kind == "numRef" and vs and all(isinstance(v, dt.date) for v in vs if v is not None) and any(v is not None for v in vs):
            # categoria de datas: vira texto ("jan/26"); visualizadores simples não lidam com eixo de datas
            pts = "".join(f'<pt idx="{i}"><v>{xml_esc(MESES[v.month - 1] + "/" + str(v.year)[2:])}</v></pt>' for i, v in enumerate(vs) if v is not None)
            return f'<strRef><f>{ftxt}</f><strCache><ptCount val="{len(vs)}"/>{pts}</strCache></strRef>'
        if kind == "numRef" and all(v is None or isinstance(v, (int, float)) for v in vs):
            pts = "".join(f'<pt idx="{i}"><v>{excel_num(v)}</v></pt>' for i, v in enumerate(vs) if v is not None)
            return f'<numRef><f>{ftxt}</f><numCache><formatCode>General</formatCode><ptCount val="{len(vs)}"/>{pts}</numCache></numRef>'
        pts = "".join(f'<pt idx="{i}"><v>{xml_esc(v.strftime("%b/%Y") if isinstance(v, dt.date) else v)}</v></pt>' for i, v in enumerate(vs) if v is not None)
        tag = "strRef" if kind == "strRef" else "numRef"
        if kind == "numRef":
            # categoria de texto lida como número: vira strRef com cache de texto
            return f'<strRef><f>{ftxt}</f><strCache><ptCount val="{len(vs)}"/>{pts}</strCache></strRef>'
        return f'<{tag}><f>{ftxt}</f><strCache><ptCount val="{len(vs)}"/>{pts}</strCache></{tag}>'

    tmp = path + ".cache.tmp"
    with zipfile.ZipFile(path) as zin, zipfile.ZipFile(tmp, "w", zipfile.ZIP_DEFLATED) as zout:
        for item in zin.infolist():
            data = zin.read(item.filename)
            if item.filename in idx and idx[item.filename] in vals.sheetnames:
                ws = vals[idx[item.filename]]
                data = cell_re.sub(lambda m: cell_xml(ws, m), data.decode("utf-8")).encode("utf-8")
            elif item.filename.startswith("xl/charts/chart") and item.filename.endswith(".xml"):
                data = ref_re.sub(ref_xml, data.decode("utf-8")).encode("utf-8")
            zout.writestr(item, data)
    shutil.move(tmp, path)
    try:
        shutil.rmtree(os.path.dirname(os.path.dirname(calc)), ignore_errors=True)
    except Exception:
        pass
    return f"{errors} fórmula(s) com erro depois de calcular (#REF!, #DIV/0!…): confira" if errors else None


def main():
    spec = json.load(open(sys.argv[1], encoding="utf-8"))
    b = Book(spec, spec.get("base_dir") or os.getcwd())
    b.build(sys.argv[2])
    sheets = [f"{ws.title} ({ws.max_row}×{ws.max_column})" for ws in b.wb.worksheets]
    print(json.dumps({"ok": True, "blocks": len(sheets), "sheets": sheets, "warnings": warnings}, ensure_ascii=False))


if __name__ == "__main__":
    main()
