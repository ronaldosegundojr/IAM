# -*- coding: utf-8 -*-
"""Gerador de apresentações do IAM (ferramenta create_pptx).

Padrão "executivo/analítico": base neutra (branco, cinza-azulado, quase-preto) com 1 ou 2
cores de marca, tag acima do título, título que diz a conclusão, subtítulo com métrica e
período, números sempre com variação colorida, caixa "O QUE ISSO DIZ" interpretando os
dados, fonte e período no rodapé, gráficos nativos editáveis e números no formato brasileiro.

Uso: python iam_pptx.py spec.json saida.pptx
"""
import json
import math
import os
import re
import sys

from pptx import Presentation
from pptx.chart.data import CategoryChartData
from pptx.dml.color import RGBColor
from pptx.enum.chart import XL_CHART_TYPE, XL_LABEL_POSITION, XL_LEGEND_POSITION
from pptx.enum.shapes import MSO_CONNECTOR, MSO_SHAPE
from pptx.enum.text import MSO_ANCHOR, PP_ALIGN
from pptx.oxml.ns import qn
from pptx.util import Emu, Inches, Pt

W, H = 13.333, 7.5
M = 0.6
SYM = "Segoe UI Symbol"

# cores de marca por paleta: a (principal), b (segunda), c (terceira), dark (quase-preto da marca)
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
    "coral": dict(a="F96167", b="2F3C7E", c="F9C74F", dark="2A2F4F"),
    "vinho": dict(a="6D2E46", b="D4A373", c="2F3C7E", dark="2E1520"),
    "mono": dict(a="222222", b="C0392B", c="6F6F6F", dark="111111"),
}
ICONS = {
    "check": "✓", "ok": "✓", "estrela": "★", "star": "★", "alvo": "◎", "target": "◎", "objetivo": "◎",
    "crescimento": "↗", "trend": "↗", "grafico": "↗", "alerta": "⚠", "warning": "⚠", "atrito": "⚠", "friccao": "⚠",
    "config": "⚙", "engrenagem": "⚙", "bandeira": "⚑", "flag": "⚑", "raio": "⚡", "rapido": "⚡",
    "coracao": "♥", "diamante": "◆", "valor": "◆", "telefone": "☎", "email": "✉", "casa": "⌂", "home": "⌂",
    "busca": "⚲", "search": "⚲", "lupa": "⚲", "dados": "▣", "data": "▣", "lista": "≡", "lab": "⚗", "teste": "⚗",
    "editar": "✎", "relogio": "◷", "tempo": "◷", "pessoa": "☺", "usuario": "☺", "pessoas": "☺", "dinheiro": "$",
    "percentual": "%", "seta": "➜", "ciclo": "⟳", "mais": "+", "foguete": "➶", "escala": "➶", "ideia": "✺",
    "celular": "▮", "app": "▮", "mobile": "▮", "web": "◍", "mundo": "◍", "documento": "▤", "carrinho": "⊞",
    "cadeado": "⊡", "nota": "♪", "trofeu": "♛", "x": "✕", "pin": "⌖", "funil": "⏷", "olho": "◉",
}
warnings = []

# ícones Lucide (ISC) já convertidos em PNG branco; o IAM extrai em ~/.iam/assets/icons
ICON_DIR = os.environ.get("IAM_ICONS", "")
try:
    ICON_ALIASES = json.load(open(os.path.join(ICON_DIR, "aliases.json"), encoding="utf-8")) if ICON_DIR else {}
except Exception:
    ICON_ALIASES = {}
SYNONYMS = {"pessoas": "grupo", "usuario": "pessoa", "users": "grupo", "user": "pessoa", "friccao": "alerta", "atrito": "alerta",
            "trend": "crescimento", "target": "alvo", "search": "busca", "data": "dados", "chart": "grafico", "rapido": "raio",
            "documento": "doc", "home": "casa", "flag": "bandeira", "engrenagem": "config", "tempo": "relogio", "mobile": "celular",
            "app": "celular", "valor": "diamante", "star": "estrela", "warning": "alerta", "globe": "web", "money": "dinheiro",
            "ideia": "lampada", "seguro": "seguranca", "entrega": "caminhao", "produto": "pacote", "vendas": "carrinho"}


def icon_file(name):
    n = str(name or "").strip().lower().replace(" ", "_").replace("-", "_")
    n = SYNONYMS.get(n, n)
    if not ICON_DIR:
        return None
    cand = [ICON_ALIASES.get(n), str(name or "").strip().lower()]
    for c in cand:
        if c:
            f = os.path.join(ICON_DIR, c + ".png")
            if os.path.exists(f):
                return f
    return None


# ---------------- ícones desenhados (traço branco, iguais em qualquer PC) ----------------
def draw_icon(name, px=256, color=(255, 255, 255, 255)):
    """Desenha ícones simples com Pillow (dependência do python-pptx). Devolve PNG em bytes ou None."""
    try:
        from PIL import Image, ImageDraw
    except Exception:
        return None
    import io
    S = px
    im = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    w = max(8, S // 10)
    c = color
    n = str(name or "").lower()
    alias = {"lupa": "busca", "search": "busca", "grafico": "dados", "data": "dados", "chart": "dados", "trend": "crescimento",
             "target": "alvo", "objetivo": "alvo", "ok": "check", "warning": "alerta", "atrito": "alerta", "friccao": "alerta",
             "usuario": "pessoa", "user": "pessoa", "pessoas": "grupo", "users": "grupo", "teste": "lab", "foguete": "escala",
             "valor": "diamante", "star": "estrela", "mobile": "celular", "app": "celular", "mundo": "web", "globe": "web",
             "tempo": "relogio", "home": "casa", "flag": "bandeira", "engrenagem": "config", "rapido": "raio", "documento": "doc",
             "carrinho": "carrinho", "seguranca": "cadeado", "ideia": "lampada"}
    n = alias.get(n, n)
    def L(*pts):
        d.line(pts, fill=c, width=w, joint="curve")
    def C(cx, cy, r, fill=None):
        d.ellipse([cx - r, cy - r, cx + r, cy + r], outline=c, width=w, fill=fill)
    s = S / 100
    if n == "busca":
        C(42 * s, 42 * s, 24 * s); L((60 * s, 60 * s), (82 * s, 82 * s))
    elif n == "dados":
        for i, hgt in enumerate((35, 60, 45, 75)):
            x = (18 + i * 19) * s
            d.rectangle([x, (88 - hgt) * s, x + 11 * s, 88 * s], fill=c)
    elif n == "crescimento":
        L((12 * s, 78 * s), (38 * s, 52 * s), (55 * s, 66 * s), (86 * s, 30 * s)); L((64 * s, 28 * s), (88 * s, 28 * s), (88 * s, 52 * s))
    elif n == "alvo":
        C(50 * s, 50 * s, 36 * s); C(50 * s, 50 * s, 20 * s); C(50 * s, 50 * s, 5 * s, fill=c)
    elif n == "check":
        L((18 * s, 52 * s), (40 * s, 74 * s), (84 * s, 28 * s))
    elif n == "alerta":
        d.polygon([(50 * s, 12 * s), (90 * s, 84 * s), (10 * s, 84 * s)], outline=c, width=w)
        L((50 * s, 38 * s), (50 * s, 60 * s)); C(50 * s, 72 * s, 3 * s, fill=c)
    elif n == "pessoa":
        C(50 * s, 32 * s, 16 * s); d.arc([18 * s, 56 * s, 82 * s, 120 * s], 180, 360, fill=c, width=w)
    elif n == "grupo":
        C(36 * s, 34 * s, 13 * s); C(66 * s, 38 * s, 11 * s)
        d.arc([10 * s, 56 * s, 62 * s, 110 * s], 180, 360, fill=c, width=w); d.arc([48 * s, 58 * s, 90 * s, 104 * s], 200, 360, fill=c, width=w)
    elif n == "lab":
        L((40 * s, 14 * s), (40 * s, 42 * s), (16 * s, 84 * s), (84 * s, 84 * s), (60 * s, 42 * s), (60 * s, 14 * s)); L((32 * s, 14 * s), (68 * s, 14 * s))
        d.polygon([(26 * s, 68 * s), (74 * s, 68 * s), (82 * s, 82 * s), (18 * s, 82 * s)], fill=c)
    elif n == "escala":
        L((50 * s, 88 * s), (50 * s, 16 * s)); L((28 * s, 38 * s), (50 * s, 14 * s), (72 * s, 38 * s)); L((22 * s, 88 * s), (78 * s, 88 * s))
    elif n == "diamante":
        d.polygon([(30 * s, 18 * s), (70 * s, 18 * s), (88 * s, 40 * s), (50 * s, 86 * s), (12 * s, 40 * s)], outline=c, width=w)
        L((12 * s, 40 * s), (88 * s, 40 * s)); L((50 * s, 86 * s), (36 * s, 40 * s), (44 * s, 18 * s)); L((50 * s, 86 * s), (64 * s, 40 * s), (56 * s, 18 * s))
    elif n == "estrela":
        import math as m_
        pts = []
        for k in range(10):
            r = 40 if k % 2 == 0 else 17
            a = -m_.pi / 2 + k * m_.pi / 5
            pts.append(((50 + r * m_.cos(a)) * s, (54 + r * m_.sin(a)) * s))
        d.polygon(pts, fill=c)
    elif n == "celular":
        d.rounded_rectangle([28 * s, 8 * s, 72 * s, 92 * s], radius=9 * s, outline=c, width=w); C(50 * s, 80 * s, 3 * s, fill=c)
    elif n == "web":
        C(50 * s, 50 * s, 38 * s); d.ellipse([33 * s, 12 * s, 67 * s, 88 * s], outline=c, width=w); L((12 * s, 50 * s), (88 * s, 50 * s))
    elif n == "relogio":
        C(50 * s, 50 * s, 38 * s); L((50 * s, 26 * s), (50 * s, 50 * s), (68 * s, 62 * s))
    elif n == "casa":
        L((12 * s, 48 * s), (50 * s, 14 * s), (88 * s, 48 * s)); L((24 * s, 40 * s), (24 * s, 86 * s), (76 * s, 86 * s), (76 * s, 40 * s))
    elif n == "bandeira":
        L((24 * s, 90 * s), (24 * s, 12 * s)); d.polygon([(24 * s, 14 * s), (80 * s, 26 * s), (24 * s, 50 * s)], fill=c)
    elif n == "config":
        import math as m_
        for k in range(8):
            a = k * m_.pi / 4
            L(((50 + 26 * m_.cos(a)) * s, (50 + 26 * m_.sin(a)) * s), ((50 + 40 * m_.cos(a)) * s, (50 + 40 * m_.sin(a)) * s))
        C(50 * s, 50 * s, 26 * s); C(50 * s, 50 * s, 9 * s)
    elif n == "raio":
        d.polygon([(58 * s, 8 * s), (22 * s, 56 * s), (46 * s, 56 * s), (40 * s, 92 * s), (78 * s, 42 * s), (54 * s, 42 * s)], fill=c)
    elif n == "doc":
        d.polygon([(22 * s, 8 * s), (62 * s, 8 * s), (80 * s, 26 * s), (80 * s, 92 * s), (22 * s, 92 * s)], outline=c, width=w)
        for yy in (44, 60, 76):
            L((34 * s, yy * s), (68 * s, yy * s))
    elif n == "carrinho":
        L((8 * s, 18 * s), (22 * s, 18 * s), (32 * s, 66 * s), (80 * s, 66 * s), (88 * s, 32 * s), (26 * s, 32 * s)); C(38 * s, 82 * s, 6 * s, fill=c); C(74 * s, 82 * s, 6 * s, fill=c)
    elif n == "cadeado":
        d.rounded_rectangle([22 * s, 44 * s, 78 * s, 90 * s], radius=6 * s, fill=c); d.arc([32 * s, 12 * s, 68 * s, 60 * s], 180, 360, fill=c, width=w)
        L((32 * s, 36 * s), (32 * s, 46 * s)); L((68 * s, 36 * s), (68 * s, 46 * s))
    elif n == "olho":
        d.chord([8 * s, 24 * s, 92 * s, 96 * s], 200, 340, outline=c, width=w); d.chord([8 * s, 4 * s, 92 * s, 76 * s], 20, 160, outline=c, width=w); C(50 * s, 50 * s, 12 * s, fill=c)
    elif n == "email":
        d.rectangle([10 * s, 22 * s, 90 * s, 78 * s], outline=c, width=w); L((10 * s, 22 * s), (50 * s, 54 * s), (90 * s, 22 * s))
    elif n == "dinheiro":
        C(50 * s, 50 * s, 38 * s); L((50 * s, 20 * s), (50 * s, 80 * s)); d.arc([34 * s, 28 * s, 66 * s, 52 * s], 60, 300, fill=c, width=w); d.arc([34 * s, 48 * s, 66 * s, 72 * s], 240, 480, fill=c, width=w)
    elif n == "lampada":
        C(50 * s, 40 * s, 26 * s); L((40 * s, 74 * s), (60 * s, 74 * s)); L((42 * s, 86 * s), (58 * s, 86 * s))
    elif n == "lista":
        for yy in (25, 50, 75):
            C(18 * s, yy * s, 5 * s, fill=c); L((32 * s, yy * s), (88 * s, yy * s))
    elif n == "ciclo":
        d.arc([14 * s, 14 * s, 86 * s, 86 * s], 30, 330, fill=c, width=w); d.polygon([(80 * s, 18 * s), (88 * s, 42 * s), (64 * s, 36 * s)], fill=c)
    elif n == "coracao":
        C(34 * s, 38 * s, 18 * s, fill=c); C(66 * s, 38 * s, 18 * s, fill=c); d.polygon([(17 * s, 44 * s), (83 * s, 44 * s), (50 * s, 86 * s)], fill=c)
    else:
        return None
    buf = io.BytesIO()
    im.save(buf, "PNG")
    buf.seek(0)
    return buf



def rgb(h):
    return RGBColor.from_string(h.upper())


def mix(h1, h2, t):
    """Mistura h1 com h2 (t=0 → h1, t=1 → h2)."""
    a = [int(h1[i:i + 2], 16) for i in (0, 2, 4)]
    b = [int(h2[i:i + 2], 16) for i in (0, 2, 4)]
    return "".join(f"{round(x + (y - x) * t):02X}" for x, y in zip(a, b))


def tint(h, t):
    return mix(h, "FFFFFF", t)


# ---------------- números no formato brasileiro ----------------
def _br(s):
    return s.replace(",", "X").replace(".", ",").replace("X", ".")


def fmt(v, kind="decimal", cur="R$", compact=False, dec=None):
    if v is None or v == "":
        return ""
    if isinstance(v, str):
        return v
    kind = kind or "decimal"
    if kind == "percent":
        x = v * 100 if abs(v) <= 1.5 else v
        if dec is None:
            dec = 1 if abs(round(x, 1) - x) < 0.005 else 2
        return _br(f"{x:,.{dec}f}") + "%"
    if kind == "pp":
        return _br(f"{v:,.{1 if dec is None else dec}f}") + " p.p."
    if compact and abs(v) >= 1_000_000:
        n = v / 1_000_000
        s = _br(f"{n:,.2f}" if abs(n) < 100 else f"{n:,.0f}") + " mi"
        return (cur + " " + s) if kind == "currency" else s
    if compact and abs(v) >= 100_000 and kind == "currency":
        return cur + " " + _br(f"{v / 1000:,.0f}") + " mil"
    if kind == "currency":
        d = dec if dec is not None else (0 if float(v).is_integer() and abs(v) >= 1000 else 2)
        return cur + " " + _br(f"{v:,.{d}f}")
    if kind == "integer":
        return _br(f"{round(v):,}")
    d = dec if dec is not None else (0 if float(v).is_integer() else 2)
    return _br(f"{v:,.{d}f}")


def fmt_delta(v, kind="percent"):
    """Variação com sinal: +11,5% / −26,2%."""
    if v is None or v == "":
        return "", 0
    if isinstance(v, str):
        s = v.strip()
        sign = -1 if s.startswith(("-", "−", "▼")) else (1 if s.startswith(("+", "▲")) else 0)
        return s.replace("-", "−", 1) if s.startswith("-") else s, sign
    sign = 1 if v > 0 else (-1 if v < 0 else 0)
    body = fmt(abs(v), kind)
    return ("+" if sign > 0 else "−" if sign < 0 else "") + body, sign


def numfmt(kind, cur="R$"):
    return {"currency": f'"{cur}" #,##0', "percent": "0.0%", "integer": "#,##0"}.get(kind, "#,##0.0")


# ---------------- texto com marcação ----------------
TOKEN = re.compile(r"(\*\*.+?\*\*|==.+?==|\{[+\-−].+?\})")


def parse_markup(text, base, accent, pos, neg):
    """**negrito**, ==destaque na cor da marca==, {+11,5%} verde, {-3,2%} vermelho."""
    runs = []
    for part in TOKEN.split(str(text)):
        if not part:
            continue
        if part.startswith("**") and part.endswith("**"):
            runs.append((part[2:-2], dict(base, bold=True)))
        elif part.startswith("==") and part.endswith("=="):
            runs.append((part[2:-2], dict(base, bold=True, color=accent)))
        elif part.startswith("{") and part.endswith("}"):
            t = part[1:-1]
            runs.append((t.replace("-", "−", 1) if t.startswith("-") else t, dict(base, bold=True, color=pos if t[0] == "+" else neg)))
        else:
            runs.append((part, dict(base)))
    return runs


def plain(text):
    return TOKEN.sub(lambda m: m.group(0).strip("*=").strip("{}"), str(text or ""))


def fit_size(text, w_in, h_in, maxs, mins=9, line=1.2, cw=0.52):
    text = plain(text)
    for s in range(int(maxs), int(mins) - 1, -1):
        per_line = max(1, int(w_in * 72 / (s * cw)))
        lines = 0
        for para in text.split("\n"):
            n, cur = 1, 0
            for wd in para.split(" "):
                L = len(wd) + (1 if cur else 0)
                if cur + L > per_line and cur:
                    n, cur = n + 1, len(wd)
                else:
                    cur += L
            lines += n
        if lines * s * line / 72 <= h_in:
            return s
    warnings.append(f"texto não coube: \"{text[:60]}…\" (encurte)")
    return mins


def fit_lines(text, w_in, size, cw=0.52):
    """Quantas linhas o texto ocupa numa caixa de largura w_in com fonte size."""
    per_line = max(1, int(w_in * 72 / (size * cw)))
    lines = 0
    for para in str(text).split("\n"):
        n, cur = 1, 0
        for wd in para.split(" "):
            L = len(wd) + (1 if cur else 0)
            if cur + L > per_line and cur:
                n, cur = n + 1, len(wd)
            else:
                cur += L
        lines += n
    return lines


def one_line(text, w_in, maxs, mins=14, cw=0.56):
    n = max(1, len(plain(text)))
    return max(mins, min(maxs, int(w_in * 72 / (n * cw))))


class Deck:
    def __init__(self, spec):
        self.spec = spec
        pal = str(spec.get("palette", "analytics")).lower()
        if pal not in PALETTES:
            warnings.append(f"paleta '{pal}' não existe; usei analytics")
            pal = "analytics"
        b = dict(PALETTES[pal])
        for k, v in (spec.get("colors") or {}).items():  # cores da marca do usuário
            if k in ("a", "b", "c", "dark") and re.fullmatch(r"[0-9A-Fa-f]{6}", str(v).lstrip("#")):
                b[k] = str(v).lstrip("#").upper()
        self.c = b
        self.ink, self.ink2, self.line = "1A1F2B", "5B6475", "DCE2EC"
        self.panel, self.zebra = "F2F5F9", "F6F8FB"
        self.pos, self.neg = "0E8A4F", "C62828"
        f = spec.get("fonts") or {}
        self.head, self.body = f.get("head", "Arial"), f.get("body", "Arial")
        self.cur = spec.get("currency", "R$")
        self.brand = spec.get("brand") or {}
        self.prs = Presentation()
        self.prs.slide_width, self.prs.slide_height = Inches(W), Inches(H)
        self.blank = self.prs.slide_layouts[6]
        self.n = 0
        self.placed = []  # textos colocados: (slide, x, y, w, h, texto, tamanho, entrelinha)
        cp = self.prs.core_properties
        cp.title, cp.author = spec.get("title", ""), spec.get("author", "IAM")

    # ---------- primitivas ----------
    def tb(self, s, x, y, w, h, text, size=14, color=None, bold=False, italic=False, font=None, align="l",
           anchor="t", fit=True, mins=9, markup=True, spacing=None, name=None, upper=False, line=1.2, extra=None):
        box = s.shapes.add_textbox(Inches(x), Inches(y), Inches(w), Inches(h))
        if name:
            box.name = name
        tf = box.text_frame
        tf.word_wrap = True
        tf.margin_left = tf.margin_right = tf.margin_top = tf.margin_bottom = 0
        tf.vertical_anchor = {"t": MSO_ANCHOR.TOP, "m": MSO_ANCHOR.MIDDLE, "b": MSO_ANCHOR.BOTTOM}[anchor]
        text = str(text if text is not None else "")
        if upper:
            text = text.upper()
        sz = fit_size(text, w, h, size, mins, line) if fit else size
        if fit and text.strip() and sz < size * 0.72 and size >= 12:
            warnings.append(f"slide {self.n}: texto reduzido para {sz}pt para caber (\"{plain(text)[:40]}…\"); encurte para ficar legível")
        if text.strip():
            pt = plain(text)
            nl = fit_lines(pt, w, sz)
            rw = min(w, max(len(l_) for l_ in pt.split("\n")) * sz * (0.55 if bold else 0.5) / 72) if nl == 1 else w
            rx = x if align == "l" else (x + w - rw if align == "r" else x + (w - rw) / 2)
            self.placed.append((self.n, rx, y, rw, h, pt, sz, line, nl))
        base = dict(size=sz, bold=bold, italic=italic, color=color or self.ink, font=font or self.body)
        runs = parse_markup(text, base, self.c["a"], self.pos, self.neg) if markup else [(text, base)]
        if extra:
            runs += [(t, dict(base, **o)) for t, o in extra]
        al = {"l": PP_ALIGN.LEFT, "c": PP_ALIGN.CENTER, "r": PP_ALIGN.RIGHT}[align]
        p = tf.paragraphs[0]
        p.alignment = al
        if spacing:
            p.space_after = Pt(spacing)
        for t, o in runs:
            parts = t.replace("R$ ", "R$ ").split("\n")
            for i, part in enumerate(parts):
                if i:
                    p = tf.add_paragraph()
                    p.alignment = al
                    if spacing:
                        p.space_after = Pt(spacing)
                if not part:
                    continue
                r = p.add_run()
                r.text = part
                ft = r.font
                ft.size, ft.bold, ft.italic, ft.name = Pt(o["size"]), o["bold"], o["italic"], o["font"]
                ft.color.rgb = rgb(o["color"])
        return box

    def box(self, s, x, y, w, h, fill=None, line=None, lw=0.75, radius=0.06, name=None, alpha=None, oval=False):
        kind = MSO_SHAPE.OVAL if oval else (MSO_SHAPE.ROUNDED_RECTANGLE if radius else MSO_SHAPE.RECTANGLE)
        shp = s.shapes.add_shape(kind, Inches(x), Inches(y), Inches(w), Inches(h))
        if radius and not oval:
            shp.adjustments[0] = min(0.5, radius / max(0.05, min(w, h)))
        if fill:
            shp.fill.solid()
            shp.fill.fore_color.rgb = rgb(fill)
            if alpha is not None:
                sf = shp.fill._xPr.find(qn("a:solidFill"))
                clr = sf[0]
                a = clr.makeelement(qn("a:alpha"), {"val": str(int(alpha * 1000))})
                clr.append(a)
        else:
            shp.fill.background()
        if line:
            shp.line.color.rgb = rgb(line)
            shp.line.width = Pt(lw)
        else:
            shp.line.fill.background()
        shp.shadow.inherit = False
        if name:
            shp.name = name
        tf = shp.text_frame
        tf.margin_left = tf.margin_right = tf.margin_top = tf.margin_bottom = 0
        return shp

    def label_in(self, shp, text, size=11, color="FFFFFF", bold=True, align="c", font=None):
        tf = shp.text_frame
        tf.word_wrap = True
        tf.margin_left = tf.margin_right = Inches(0.12)
        tf.vertical_anchor = MSO_ANCHOR.MIDDLE
        p = tf.paragraphs[0]
        p.alignment = {"l": PP_ALIGN.LEFT, "c": PP_ALIGN.CENTER, "r": PP_ALIGN.RIGHT}[align]
        r = p.add_run()
        r.text = str(text)
        r.font.size, r.font.bold, r.font.name = Pt(size), bold, font or self.body
        r.font.color.rgb = rgb(color)

    def icon(self, s, x, y, d, name, fill, color="FFFFFF", radius=0.1):
        shp = self.box(s, x, y, d, d, fill=fill, radius=radius if radius else None, name=f"Ícone {name}", oval=radius is None)
        key = str(name or "")
        if key.isdigit() or len(key) <= 2:  # número ou sinal: escreve
            self.label_in(shp, key or "•", size=max(9, int(d * 28)), color=color, bold=True)
            shp.text_frame.margin_left = shp.text_frame.margin_right = 0
            return shp
        png = icon_file(key) or draw_icon(key)
        if png is not None:
            pad = d * 0.2
            pic = s.shapes.add_picture(png, Inches(x + pad), Inches(y + pad), Inches(d - 2 * pad), Inches(d - 2 * pad))
            pic.name = f"Ícone {key}"
            return shp
        g = ICONS.get(key.lower(), "•")
        self.label_in(shp, g, size=max(9, int(d * 30)), color=color, font=SYM, bold=False)
        shp.text_frame.margin_left = shp.text_frame.margin_right = 0
        return shp

    def hline(self, s, x1, y1, x2, y2, color, w=1.0, alpha=None):
        c = s.shapes.add_connector(MSO_CONNECTOR.STRAIGHT, Inches(x1), Inches(y1), Inches(x2), Inches(y2))
        c.line.color.rgb = rgb(color)
        c.line.width = Pt(w)
        return c

    def bg(self, s, color, grad_to=None):
        f = s.background.fill
        if grad_to:
            f.gradient()
            f.gradient_angle = 315
            st = f.gradient_stops
            st[0].color.rgb, st[0].position = rgb(color), 0
            st[1].color.rgb, st[1].position = rgb(grad_to), 1.0
        else:
            f.solid()
            f.fore_color.rgb = rgb(color)

    def network(self, s, x, y, w, h, color):
        """Grafismo de rede (nós ligados), como nas capas de seção."""
        pts = [(0.1, 0.35), (0.42, 0.05), (0.82, 0.3), (0.55, 0.55), (0.0, 0.82), (0.32, 1.0), (0.78, 0.9)]
        P = [(x + px * w, y + py * h) for px, py in pts]
        for a, b in [(0, 1), (1, 2), (0, 3), (2, 3), (0, 4), (4, 5), (3, 5), (5, 6), (6, 2), (3, 6)]:
            self.hline(s, *P[a], *P[b], color, 1.25)
        for i, (px, py) in enumerate(P):
            d = 0.26 if i == 3 else 0.17
            self.box(s, px - d / 2, py - d / 2, d, d, fill="EAF0FF", radius=None, oval=True)

    def new(self, dark=False):
        s = self.prs.slides.add_slide(self.blank)
        self.n += 1
        if dark:
            self.bg(s, self.c["dark"], mix(self.c["dark"], self.c["a"], 0.35))
        else:
            self.bg(s, "FFFFFF")
        return s

    # ---------- moldura dos slides de conteúdo ----------
    def chrome(self, s, d, dark=False):
        """Tag, marca, título, subtítulo, rodapé. Devolve o y onde o conteúdo começa."""
        sp = self.spec
        ink = "FFFFFF" if dark else self.ink
        if sp.get("classification"):
            self.tb(s, M - 0.15, 0.12, 3, 0.2, sp["classification"], size=8, color="9AA3B2", fit=False, markup=False)
        y = 0.42
        eb = d.get("eyebrow") or d.get("tag")
        if eb:
            style = d.get("eyebrow_style", sp.get("eyebrow_style", "pill"))
            if style == "pill":
                wpill = min(5.5, 0.35 + len(eb) * 0.095)
                shp = self.box(s, M, y, wpill, 0.32, fill=self.c["dark"] if not dark else self.c["a"], radius=0.03, name="Tag")
                self.label_in(shp, eb.upper(), size=10.5)
                y += 0.48
            else:
                self.tb(s, M, y, 8, 0.28, eb, size=11, bold=True, color=self.c["b"], fit=False, upper=True, markup=False)
                y += 0.34
        if self.brand.get("name"):
            self.tb(s, W - M - 4, 0.38, 4, 0.36, self.brand["name"], size=18, bold=True, color=ink, align="r", fit=False, markup=False)
            if self.brand.get("tagline"):
                self.tb(s, W - M - 4, 0.74, 4, 0.22, self.brand["tagline"], size=9.5, color="9AA3B2" if dark else self.ink2, align="r", fit=False, markup=False)
        tw = W - 2 * M - (2.6 if self.brand.get("name") and not eb else 0)
        tsize = d.get("title_size", 32)
        self.tb(s, M, y, tw, 0.7, d.get("title", ""), size=tsize, mins=22, bold=True, font=self.head, color=ink,
                anchor="b", name="Título", markup=False, upper=d.get("upper", False))
        y += 0.75
        if d.get("subtitle"):
            self.tb(s, M, y + 0.02, W - 2 * M, 0.34, d["subtitle"], size=14, mins=11, color="C9D1DF" if dark else self.ink2, name="Subtítulo")
            y += 0.42
        # rodapé
        fl = d.get("source") or sp.get("footer") or ""
        if sp.get("footer") and d.get("source"):
            fl = f"{sp['footer']} · Fonte: {d['source']}"
        elif d.get("source"):
            fl = "Fonte: " + d["source"]
        if fl:
            self.tb(s, M, H - 0.38, 8.2, 0.22, fl, size=8.5, color="9AA3B2", fit=False, markup=False, name="Rodapé")
        fr = d.get("period") or sp.get("period") or ""
        self.tb(s, W - M - 4.2, H - 0.38, 4.2, 0.22, (fr + "   " if fr else "") + str(self.n), size=8.5, color="9AA3B2",
                align="r", fit=False, markup=False, name="Período e página")
        return y + 0.25

    def insight(self, s, x, y, w, h, label, text, color=None, size=13.5):
        """Caixa 'O QUE ISSO DIZ' com barra lateral colorida."""
        color = color or self.c["b"]
        self.box(s, x, y, w, h, fill="FAFBFD", line=self.line, radius=0.05, name=f"Leitura {label}")
        self.box(s, x, y + 0.08, 0.07, h - 0.16, fill=color, radius=None, name="Barra")
        ty = y + 0.18
        if label:
            self.tb(s, x + 0.3, ty, w - 0.5, 0.26, label, size=11, bold=True, color=color, upper=True, fit=False, markup=False)
            ty += 0.34
        self.tb(s, x + 0.3, ty, w - 0.5, h - (ty - y) - 0.15, text, size=size, mins=9.5, color=self.ink)

    def notes(self, s, d):
        if d.get("speaker"):
            s.notes_slide.notes_text_frame.text = d["speaker"]

    def delta_run(self, dv, good="up", kind="percent", suffix=""):
        txt, sign = fmt_delta(dv, kind)
        if not txt:
            return "", self.ink2
        better = sign > 0 if good == "up" else sign < 0
        col = self.ink2 if sign == 0 else (self.pos if better else self.neg)
        return txt + suffix, col

    # =============== tipos de slide ===============
    def cover(self, d):
        if d.get("variant") == "dark" or not (d.get("items") or d.get("heading")):
            return self.cover_dark(d)
        s = self.new()
        c = self.c
        lw = W * 0.44
        p = self.box(s, 0, 0, lw, H, fill=c["dark"], radius=None, name="Painel")
        p.fill.gradient()
        p.fill.gradient_angle = 300
        st = p.fill.gradient_stops
        st[0].color.rgb, st[1].color.rgb = rgb(c["dark"]), rgb(mix(c["dark"], c["b"], 0.28))
        y = 2.25
        if d.get("kicker"):
            self.tb(s, M, y, lw - 1.2, 0.3, d["kicker"], size=13, color="C9D1DF", fit=False, markup=False)
            y += 0.36
        self.tb(s, M, y, lw - 1.0, 1.0, d.get("title", ""), size=40, mins=26, bold=True, font=self.head, color="FFFFFF", markup=False)
        y += 1.15
        if d.get("objective") or d.get("subtitle"):
            self.tb(s, M, y + 0.2, lw - 1.2, 2.3, d.get("objective") or d.get("subtitle"), size=15, mins=11, color="E3E8F0", line=1.35)
        if self.brand.get("name"):
            self.tb(s, M, H - 0.6, lw - 1, 0.3, self.brand["name"], size=13, bold=True, color="FFFFFF", fit=False, markup=False)
        rx = lw + 0.7
        rw = W - rx - M
        y = 1.0
        if d.get("heading"):
            self.tb(s, rx, y, rw, 0.4, d["heading"], size=18, bold=True, color=c["b"], fit=False, markup=False)
            y += 0.5
        if d.get("subheading"):
            self.tb(s, rx, y, rw, 0.8, d["subheading"], size=20, mins=14, bold=True, color=self.ink)
            y += 0.95
        items = d.get("items", [])[:5]
        for it in items:
            it = it if isinstance(it, dict) else {"text": str(it)}
            self.icon(s, rx, y, 0.5, it.get("icon", "check"), c["dark"])
            self.tb(s, rx + 0.75, y, rw - 0.75, 0.5, it.get("text", it.get("title", "")), size=16, mins=11, color=self.ink, anchor="m")
            y += 0.72
        if d.get("flow"):
            fy = max(y + 0.2, H - 1.85)
            self.box(s, rx, fy, rw, 1.2, fill=self.panel, radius=0.08, name="Fluxo")
            self.flow_row(s, rx + 0.2, fy + 0.15, rw - 0.4, d["flow"][:6], small=True)
        if self.brand.get("tagline"):
            self.tb(s, W - M - 4, H - 0.5, 4, 0.25, self.brand["tagline"], size=10, color=self.ink2, align="r", fit=False, markup=False)
        self.notes(s, d)

    def cover_dark(self, d):
        s = self.new(dark=True)
        self.network(s, W * 0.58, 1.6, 4.4, 3.6, "8EA4CC")
        y = 2.3
        if d.get("kicker"):
            self.tb(s, M + 0.1, y, 6.5, 0.3, d["kicker"], size=13, color="C9D1DF", fit=False, upper=True, markup=False)
            y += 0.4
        self.tb(s, M + 0.1, y, 7.2, 1.6, d.get("title", ""), size=46, mins=28, bold=True, font=self.head, color="FFFFFF", anchor="t", markup=False)
        y += 1.7
        if d.get("subtitle"):
            self.tb(s, M + 0.1, y, 6.8, 1.0, d["subtitle"], size=17, mins=12, color="D5DCE8")
        if d.get("note"):
            self.tb(s, M + 0.1, H - 0.75, 8, 0.3, d["note"], size=11, color="A9B4C6", fit=False)
        if self.brand.get("name"):
            self.tb(s, W - M - 4, 0.4, 4, 0.36, self.brand["name"], size=18, bold=True, color="FFFFFF", align="r", fit=False, markup=False)
        self.notes(s, d)

    def section(self, d):
        s = self.new(dark=True)
        self.network(s, W * 0.57, 1.7, 4.2, 3.5, "8EA4CC")
        if self.brand.get("name"):
            self.tb(s, W - M - 4, 0.4, 4, 0.36, self.brand["name"], size=18, bold=True, color="FFFFFF", align="r", fit=False, markup=False)
        y = 2.55
        if d.get("kicker"):
            self.tb(s, M + 0.1, y, 6, 0.3, d["kicker"], size=12, color="AEB9CC", fit=False, upper=True, markup=False)
            y += 0.42
        self.tb(s, M + 0.1, y, 7, 0.95, d.get("title", ""), size=46, mins=30, bold=True, font=self.head, color="FFFFFF", markup=False)
        y += 1.0
        if d.get("pill"):
            shp = self.box(s, M + 0.1, y, min(4.5, 0.5 + len(d["pill"]) * 0.13), 0.46, fill=self.c["b"], radius=0.02, name="Pílula")
            self.label_in(shp, d["pill"], size=14)
            y += 0.6
        if d.get("subtitle"):
            self.tb(s, M + 0.1, y, 6.2, 0.9, d["subtitle"], size=14, mins=11, color="D5DCE8")
        if self.spec.get("footer"):
            self.tb(s, M + 0.1, H - 0.55, 8, 0.25, self.spec["footer"], size=10, color="AEB9CC", fit=False, markup=False)
        self.notes(s, d)

    def agenda(self, d):
        s = self.new()
        y = self.chrome(s, d)
        c = self.c
        if d.get("objective"):
            ob = d["objective"]
            shp = self.box(s, M, y, W - 2 * M, 0.62, fill=c["dark"], radius=0.05, name="Objetivo")
            lab = (ob.get("label") if isinstance(ob, dict) else "OBJETIVO PRINCIPAL")
            txt = ob.get("text") if isinstance(ob, dict) else str(ob)
            self.tb(s, M + 0.35, y, 2.6, 0.62, lab, size=12, bold=True, color=tint(c["a"], 0.35), anchor="m", upper=True, fit=False, markup=False)
            self.tb(s, M + 0.35 + 2.4, y, W - 2 * M - 3.0, 0.62, txt, size=17, mins=12, bold=True, color="FFFFFF", anchor="m")
            y += 0.85
        cols = d.get("columns", [])[:4]
        if not cols:
            return
        weights = [c_.get("weight", 1.0 + 0.6 * (len(c_.get("items", [])) > 6)) for c_ in cols]
        gap = 0.18
        total = W - 2 * M - gap * (len(cols) - 1)
        colors = [c["a"], c["c"], c["b"], c["dark"]]
        x = M
        hb = H - 0.7 - y
        for i, col in enumerate(cols):
            w = total * weights[i] / sum(weights)
            colr = col.get("color") or colors[i % 4]
            colr = colr.lstrip("#")
            hdr = self.box(s, x, y, w, 0.58, fill=colr, radius=None, name=f"Coluna {i+1}")
            self.label_in(hdr, col.get("title", ""), size=16, align="l")
            hdr.text_frame.margin_left = Inches(0.25)
            self.box(s, x, y + 0.58, w, hb - 0.58, fill="FFFFFF", line=self.line, radius=None)
            yy = y + 0.78
            if col.get("subtitle"):
                self.tb(s, x + 0.25, yy, w - 0.5, 0.36, col["subtitle"], size=14, bold=True, color=self.ink, fit=False)
                yy += 0.5
            items = col.get("items", [])
            ncol = 2 if len(items) > 7 and w > 3.8 else 1
            per = math.ceil(len(items) / ncol) if items else 1
            iw = (w - 0.5) / ncol
            ih = min(0.44, (y + hb - 0.2 - yy) / max(1, per))
            if ih < 0.3:
                warnings.append(f"agenda: a coluna '{col.get('title','')}' tem itens demais; resuma em até 8")
            for k, it in enumerate(items):
                cx, cy = x + 0.25 + (k // per) * iw, yy + (k % per) * ih
                self.box(s, cx, cy + ih / 2 - 0.045, 0.09, 0.09, fill=colr, radius=None, oval=True)
                self.tb(s, cx + 0.22, cy, iw - 0.3, ih, it, size=12.5, mins=10.5, color=self.ink, anchor="m")
            x += w + gap
        self.notes(s, d)

    def kpis(self, d):
        s = self.new()
        y = self.chrome(s, d)
        items = d.get("items", [])[:8]
        n = len(items)
        per = n if n <= 4 else math.ceil(n / 2)
        rows = math.ceil(n / per) if n else 1
        gap = 0.22
        cw = (W - 2 * M - gap * (per - 1)) / per
        has_text = bool(d.get("text") or d.get("insight"))
        avail = H - 0.65 - y - (1.25 if has_text else 0)
        ch = min(2.3, (avail - gap * (rows - 1)) / rows)
        vals = [fmt(it.get("value"), it.get("format"), self.cur, compact=it.get("compact", False), dec=it.get("dec")) for it in items]
        big = min([one_line(v, cw - 0.55, 40 if rows == 1 else 34) for v in vals] or [34])
        big = max(20, min(big, int((ch - 1.05) * 72 / 1.15)))
        for i, it in enumerate(items):
            r, cidx = divmod(i, per)
            x, yy = M + cidx * (cw + gap), y + r * (ch + gap)
            hi = it.get("highlight")
            self.box(s, x, yy, cw, ch, fill=tint(self.c["b"], 0.9) if hi else tint(self.c["a"], 0.93),
                     line=self.c["b"] if hi else None, lw=1.75, radius=0.06, name=f"KPI {it.get('label','')}")
            cy = yy + 0.22
            self.tb(s, x + 0.28, cy, cw - 0.5, 0.28, it.get("label", ""), size=11, color=self.ink, upper=True, fit=True, mins=8, markup=False)
            cy += 0.36
            if it.get("rows"):
                for rr in it["rows"][:3]:
                    self.tb(s, x + 0.28, cy, cw - 0.5, 0.3, f"{rr.get('label','')}  **{fmt(rr.get('value'), rr.get('format', it.get('format')), self.cur, dec=rr.get('dec'))}**",
                            size=min(14, big * 0.5), fit=False)
                    cy += 0.31
            else:
                vh = big * 1.15 / 72
                self.tb(s, x + 0.28, cy, cw - 0.5, vh, vals[i], size=big, bold=True, color=self.ink, fit=False, markup=False)
                cy += vh + 0.05
            if it.get("delta") is not None:
                txt, col = self.delta_run(it["delta"], it.get("good", "up"), it.get("delta_format", "percent"))
                arrow = "▼ " if txt.startswith("−") else "▲ "
                comp = ("  " + it["compare"]) if it.get("compare") else ""
                self.tb(s, x + 0.28, max(cy, yy + ch - 0.45), cw - 0.5, 0.3, arrow + txt.lstrip("+−"), size=10.5, bold=True, color=col,
                        fit=False, markup=False, extra=[(comp, dict(bold=False, color=self.ink2))] if comp else None)
            elif it.get("note"):
                self.tb(s, x + 0.28, max(cy, yy + ch - 0.55), cw - 0.5, 0.45, it["note"], size=11, color=self.ink2)
        if has_text:
            ty = y + rows * ch + (rows - 1) * gap + 0.25
            if d.get("insight"):
                ins = d["insight"]
                self.insight(s, M, ty, W - 2 * M, H - 0.65 - ty, ins.get("label", "O QUE ISSO DIZ"), ins.get("text", ""))
            else:
                self.tb(s, M, ty, W - 2 * M, H - 0.65 - ty, d["text"], size=14, mins=10, color=self.ink, line=1.3)
        self.notes(s, d)

    def groups(self, d):
        """Colunas comparando grupos (ex.: Web + App, Web, App), cada uma com métricas empilhadas."""
        s = self.new()
        y = self.chrome(s, d)
        gs = d.get("groups", [])[:4]
        gap = 0.25
        cw = (W - 2 * M - gap * (len(gs) - 1)) / max(1, len(gs))
        nrow = max([len(g.get("metrics", [])) for g in gs] or [1])
        callouts = d.get("insights") or ([d["insight"]] if d.get("insight") else [])
        bottom = H - 0.65 - (1.55 if callouts else 0) - (0.45 if d.get("footnote") else 0)
        rh = min(0.95, (bottom - y - 0.65) / max(1, nrow))
        for i, g in enumerate(gs):
            x = M + i * (cw + gap)
            colr = g.get("color", self.c["dark"] if i == 0 else self.c["a"]).lstrip("#")
            hdr = self.box(s, x, y, cw, 0.5, fill=colr, radius=0.06, name=f"Grupo {g.get('title','')}")
            self.label_in(hdr, g.get("title", ""), size=15)
            yy = y + 0.6
            for m in g.get("metrics", []):
                self.box(s, x, yy, cw, rh - 0.08, fill="FFFFFF", line=self.line, radius=0.05)
                self.tb(s, x + 0.25, yy + 0.1, cw - 0.4, 0.24, m.get("label", ""), size=11, color=self.ink2, fit=False, markup=False)
                v = fmt(m.get("value"), m.get("format"), self.cur)
                vs = max(13, min(20, one_line(v, cw * 0.6, 20), int((rh - 0.38) * 72 / 1.15)))
                runs = f"**{v}**"
                if m.get("delta") is not None:
                    txt, col = self.delta_run(m["delta"], m.get("good", "up"), m.get("delta_format", "percent"))
                    runs += ("  {" + txt.replace("−", "-") + "}") if txt else ""
                    if col == self.ink2:
                        runs = f"**{v}**  {txt}"
                self.tb(s, x + 0.25, yy + 0.32, cw - 0.4, rh - 0.4, runs, size=vs, fit=False, anchor="t")
                yy += rh
        ty = y + 0.6 + nrow * rh + 0.08
        if d.get("footnote"):
            self.tb(s, M, ty, W - 2 * M, 0.4, d["footnote"], size=9.5, color=self.ink2)
            ty += 0.45
        if callouts:
            n = len(callouts[:2])
            cw2 = (W - 2 * M - 0.3 * (n - 1)) / n
            for i, ins in enumerate(callouts[:2]):
                self.insight(s, M + i * (cw2 + 0.3), ty, cw2, H - 0.6 - ty, ins.get("label", "O QUE ISSO DIZ"), ins.get("text", ""),
                             color=[self.c["a"], tint(self.c["a"], 0.35)][i % 2], size=13)
        self.notes(s, d)

    def stat(self, d):
        """Comparação em números grandes: A vs B → resultado."""
        s = self.new()
        d.setdefault("upper", True)
        y = self.chrome(s, d)
        nums = d.get("numbers", [])[:3]
        ph = 2.1
        self.box(s, M, y, W - 2 * M, ph, fill="FBF8F1", line=self.line, radius=0.06, name="Comparação")
        seps = d.get("separators", ["vs", "→"])
        cw = (W - 2 * M) / max(1, len(nums))
        for i, nn in enumerate(nums):
            x = M + i * cw
            v = fmt(nn.get("value"), nn.get("format"), self.cur, dec=nn.get("dec")) if not isinstance(nn.get("value"), str) else nn["value"]
            colr = {"a": self.c["a"], "b": self.c["b"], "ink": self.ink}.get(nn.get("color", "b" if i != 1 else "ink"), self.c["b"])
            self.tb(s, x + 0.35, y + 0.2, cw - 0.9, 1.15, v, size=one_line(v, cw - 1.0, 66, 30, 0.6), bold=True, color=colr, fit=False, markup=False, anchor="m")
            self.tb(s, x + 0.35, y + 1.35, cw - 0.9, 0.3, nn.get("label", ""), size=12, bold=True, color=self.ink, fit=False, markup=False)
            if nn.get("note"):
                self.tb(s, x + 0.35, y + 1.65, cw - 0.9, 0.3, nn["note"], size=11, color=self.ink2, fit=False, markup=False)
            if i < len(nums) - 1:
                self.tb(s, x + cw - 0.6, y + 0.5, 0.5, 0.5, seps[min(i, len(seps) - 1)], size=16 if seps[min(i, len(seps)-1)] == "vs" else 26,
                        bold=True, color=self.ink2, align="c", fit=False, markup=False, anchor="m")
        y += ph + 0.45
        items = d.get("items", [])[:3]
        if items:
            iw = (W - 2 * M - 0.4 * (len(items) - 1)) / len(items)
            for i, it in enumerate(items):
                x = M + i * (iw + 0.4)
                self.icon(s, x, y, 0.42, it.get("icon", "check"), self.c["dark"], radius=0.08)
                self.tb(s, x + 0.58, y + 0.02, iw - 0.6, 0.4, it.get("title", ""), size=15, bold=True, color=self.ink, anchor="m", fit=False)
                self.tb(s, x + 0.58, y + 0.52, iw - 0.6, H - 0.7 - y - 0.52, it.get("text", ""), size=12.5, color=self.ink2)
        self.notes(s, d)

    def table(self, d):
        s = self.new()
        y = self.chrome(s, d)
        cols = [c_ if isinstance(c_, dict) else {"header": str(c_)} for c_ in d.get("columns", [])]
        rows = d.get("rows", [])
        if len(rows) > 12:
            warnings.append(f"tabela com {len(rows)} linhas: mostrei 12; resuma ou divida em dois slides")
            rows = rows[:12]
        ins = d.get("insight")
        foot = d.get("footnote")
        bottom = H - 0.65 - (1.5 if ins else 0) - (0.35 if foot else 0)
        nrows = len(rows) + 1
        rh = min(0.6, (bottom - y) / nrows)
        hh = max(rh, 0.5)
        fs = 14 if rh >= 0.5 else 12.5 if rh >= 0.4 else 11
        kinds = [c_.get("format", "text") for c_ in cols]
        weights = [c_.get("width", 2.2 if k in ("text", "comment") else 1.3) for c_, k in zip(cols, kinds)]
        tw = W - 2 * M - (1.3 if d.get("narrow") else 0)
        gs = s.shapes.add_table(nrows, len(cols), Inches(M), Inches(y), Inches(tw), Inches(hh + rh * len(rows)))
        gs.name = "Tabela"
        t = gs.table
        tp = gs._element.graphic.graphicData.tbl.find(qn("a:tblPr"))
        if tp is not None:
            tp.set("bandRow", "0")
            tp.set("firstRow", "0")
            sid = tp.find(qn("a:tableStyleId"))
            if sid is not None:
                sid.text = "{5940675A-B579-460E-94D1-54222C63F5DA}"  # sem estilo, com grade
        for j, wgt in enumerate(weights):
            t.columns[j].width = Inches(tw * wgt / sum(weights))

        def put(i, j, runs, fill, align):
            cell = t.cell(i, j)
            cell.fill.solid()
            cell.fill.fore_color.rgb = rgb(fill)
            cell.margin_left = cell.margin_right = Inches(0.15)
            cell.margin_top = cell.margin_bottom = Inches(0.02)
            cell.vertical_anchor = MSO_ANCHOR.MIDDLE
            tf = cell.text_frame
            tf.word_wrap = True
            p = tf.paragraphs[0]
            p.alignment = {"l": PP_ALIGN.LEFT, "c": PP_ALIGN.CENTER, "r": PP_ALIGN.RIGHT}[align]
            for k, (txt, o) in enumerate(runs):
                r = p.add_run() if k or not p.runs else p.runs[0]
                r.text = txt
                r.font.size, r.font.bold, r.font.italic, r.font.name = Pt(o.get("size", fs)), o.get("bold", False), o.get("italic", False), self.body
                r.font.color.rgb = rgb(o.get("color", self.ink))
            # bordas finas
            tcPr = cell._tc.get_or_add_tcPr()
            for side in ("a:lnL", "a:lnR", "a:lnT", "a:lnB"):
                ln = tcPr.find(qn(side))
                if ln is None:
                    ln = tcPr.makeelement(qn(side), {"w": "6350"})
                    tcPr.append(ln)
                sf = ln.makeelement(qn("a:solidFill"), {})
                c = sf.makeelement(qn("a:srgbClr"), {"val": "FFFFFF" if i == 0 else self.line})
                sf.append(c)
                ln.append(sf)

        for j, c_ in enumerate(cols):
            put(0, j, [(c_.get("header", "").upper(), dict(bold=True, color=c_.get("header_color", "FFFFFF").lstrip("#"), size=fs - 1.5))],
                self.c["dark"], "l" if j == 0 else c_.get("align", "c"))
        hl_rows = set(d.get("highlight_rows", []))
        for i, row in enumerate(rows, start=1):
            fill = tint(self.c["a"], 0.93) if i % 2 == 0 else "FFFFFF"
            if (i - 1) in hl_rows:
                fill = tint(self.c["b"], 0.9)
            for j, c_ in enumerate(cols):
                v = row[j] if j < len(row) else ""
                k = kinds[j]
                runs = []
                if isinstance(v, dict):
                    main = fmt(v.get("value"), k if k not in ("text", "comment", "delta") else "decimal", self.cur) if not isinstance(v.get("value"), str) else v["value"]
                    runs.append((main, dict(bold=True)))
                    if v.get("delta") is not None:
                        txt, col = self.delta_run(v["delta"], c_.get("good", "up"), v.get("delta_format", "percent"))
                        runs.append(("  " + txt, dict(bold=True, color=col, size=fs - 2.5)))
                elif k == "delta":
                    txt, col = self.delta_run(v, c_.get("good", "up"), c_.get("delta_format", "percent"))
                    runs.append((txt, dict(bold=True, color=col)))
                elif k == "comment":
                    runs.append((str(v), dict(italic=True, color=self.ink2, size=fs - 2)))
                elif k == "text":
                    runs.append((str(v), dict(bold=j == 0 or c_.get("bold", False))))
                else:
                    runs.append((fmt(v, k, self.cur), dict(bold=c_.get("bold", False), color=self.ink2 if c_.get("muted") else self.ink)))
                put(i, j, runs, fill, "l" if (j == 0 or k in ("text", "comment")) and c_.get("align") is None else c_.get("align", "c"))
        t.rows[0].height = Inches(hh)
        for i in range(1, nrows):
            t.rows[i].height = Inches(rh)
        ty = y + hh + rh * len(rows) + 0.25
        if ins:
            self.insight(s, M, ty, W - 2 * M, min(1.45, H - 0.7 - ty - (0.35 if foot else 0)), ins.get("label", "LEITURA"), ins.get("text", ""), color=self.c["a"], size=12.5)
            ty += min(1.45, H - 0.7 - ty) + 0.1
        if foot:
            self.tb(s, M, min(ty, H - 0.85), W - 2 * M, 0.35, foot, size=9, italic=True, color="9AA3B2")
        self.notes(s, d)

    def _chart(self, s, c, x, y, w, h):
        kind = c.get("kind", "column")
        cats = [str(v) for v in c.get("categories", [])]
        series = c.get("series") or ([{"name": c.get("name", "Valor"), "values": c["values"]}] if "values" in c else [])
        if not cats or not series:
            warnings.append("gráfico sem categories/series")
            return
        if c.get("sort") in ("desc", "asc") and len(series) == 1:
            pr = sorted(zip(cats, series[0]["values"]), key=lambda t: t[1] or 0, reverse=c["sort"] == "desc")
            cats, series = [p[0] for p in pr], [{"name": series[0].get("name", ""), "values": [p[1] for p in pr]}]
        if kind in ("pie", "doughnut") and len(cats) > 6:
            warnings.append(f"{kind} com {len(cats)} fatias: prefira barras")
        cd = CategoryChartData()
        cd.categories = cats
        for se in series:
            cd.add_series(se.get("name", ""), [v if v is not None else 0 for v in se["values"]])
        T = {"column": XL_CHART_TYPE.COLUMN_CLUSTERED, "bar": XL_CHART_TYPE.BAR_CLUSTERED, "line": XL_CHART_TYPE.LINE_MARKERS,
             "area": XL_CHART_TYPE.AREA, "pie": XL_CHART_TYPE.PIE, "doughnut": XL_CHART_TYPE.DOUGHNUT,
             "stacked": XL_CHART_TYPE.COLUMN_STACKED, "stacked_bar": XL_CHART_TYPE.BAR_STACKED}.get(kind, XL_CHART_TYPE.COLUMN_CLUSTERED)
        gf = s.shapes.add_chart(T, Inches(x), Inches(y), Inches(w), Inches(h), cd)
        gf.name = "Gráfico " + (c.get("title") or kind)
        ch = gf.chart
        ch.font.name, ch.font.size = self.body, Pt(12)
        ch.font.color.rgb = rgb(self.ink2)
        nf = numfmt(c.get("format", "decimal"), self.cur)
        multi = len(series) > 1
        pal = [self.c["a"], tint(self.c["a"], 0.45), self.c["b"], self.c["c"], self.c["dark"], "9AA3B2"]
        if c.get("colors"):
            pal = [x_.lstrip("#") for x_ in c["colors"]] + pal
        ch.has_title = bool(c.get("title"))
        if c.get("title"):
            ch.chart_title.text_frame.text = c["title"]
            f = ch.chart_title.text_frame.paragraphs[0].runs[0].font
            f.size, f.bold, f.name, f.color.rgb = Pt(13), True, self.body, rgb(self.ink)
        plot = ch.plots[0]
        if kind in ("pie", "doughnut"):
            ch.has_legend = True
            ch.legend.position, ch.legend.include_in_layout = XL_LEGEND_POSITION.BOTTOM, False
            ch.legend.font.size = Pt(12)
            plot.has_data_labels = True
            dl = plot.data_labels
            dl.show_percentage, dl.show_value, dl.show_category_name = True, False, False
            dl.number_format, dl.number_format_is_linked = "0%", False
            dl.font.size, dl.font.bold = Pt(12), True
            dl.font.color.rgb = rgb("FFFFFF")
            for i, pt in enumerate(plot.series[0].points):
                pt.format.fill.solid()
                pt.format.fill.fore_color.rgb = rgb(pal[i % len(pal)])
            if kind == "doughnut":
                hs = plot._element.find(qn("c:holeSize"))
                if hs is None:
                    hs = plot._element.makeelement(qn("c:holeSize"), {})
                    plot._element.append(hs)
                hs.set("val", "60")
            return gf
        va, ca = ch.value_axis, ch.category_axis
        va.has_major_gridlines = True
        va.major_gridlines.format.line.color.rgb = rgb("E3E7EE")
        va.major_gridlines.format.line.width = Pt(0.75)
        va.tick_labels.number_format, va.tick_labels.number_format_is_linked = (c.get("axis_format") and numfmt(c["axis_format"])) or nf, False
        va.format.line.fill.background()
        va.tick_labels.font.size = Pt(11)
        ca.format.line.color.rgb = rgb("C9D0DB")
        ca.tick_labels.font.size = Pt(12)
        ca.tick_labels.font.color.rgb = rgb(self.ink)
        if c.get("max") is not None:
            va.maximum_scale = c["max"]
        if c.get("min") is not None:
            va.minimum_scale = c["min"]
        if kind == "bar":
            ca.reverse_order = True
        if kind in ("bar", "column") and not multi and not c.get("axis"):
            va.visible = False
            va.has_major_gridlines = False
        ch.has_legend = multi
        if multi:
            ch.legend.position, ch.legend.include_in_layout = XL_LEGEND_POSITION.BOTTOM, False
            ch.legend.font.size = Pt(12)
        try:
            plot.gap_width = 60
            if multi:
                plot.overlap = -5
        except Exception:
            pass
        hi = set(c.get("highlight", []) or [])
        for i, se in enumerate(plot.series):
            col = pal[i % len(pal)]
            if kind == "line":
                se.format.line.color.rgb = rgb(col)
                se.format.line.width = Pt(3)
                se.smooth = False
                se.marker.format.fill.solid()
                se.marker.format.fill.fore_color.rgb = rgb(col)
                se.marker.format.line.color.rgb = rgb(col)
            else:
                se.format.fill.solid()
                se.format.fill.fore_color.rgb = rgb(col)
                if hi and not multi:
                    for j, cat in enumerate(cats):
                        if cat in hi:
                            p = se.points[j]
                            p.format.fill.solid()
                            p.format.fill.fore_color.rgb = rgb(self.c["b"])
        if c.get("labels", kind in ("bar", "column", "stacked", "stacked_bar") or (kind == "line" and len(cats) <= 8)):
            plot.has_data_labels = True
            dl = plot.data_labels
            dl.number_format, dl.number_format_is_linked = nf, False
            dl.font.size, dl.font.bold = Pt(12), True
            dl.font.color.rgb = rgb(self.ink)
            dl.position = (XL_LABEL_POSITION.OUTSIDE_END if kind in ("bar", "column") else
                           XL_LABEL_POSITION.ABOVE if kind == "line" else XL_LABEL_POSITION.CENTER)
        return gf

    def chart(self, d):
        s = self.new()
        y = self.chrome(s, d)
        side = d.get("insight") or d.get("metrics") or d.get("notes")
        note = d.get("axis_note")
        bottom = H - 0.6 - (0.85 if note else 0)
        cw = (W - 2 * M) * (0.63 if side else 1.0)
        self._chart(s, d.get("chart", {}), M - 0.1, y, cw, bottom - y)
        if note:
            ny = bottom + 0.08
            self.box(s, M, ny, cw - 0.2, 0.68, fill="FFFFFF", line=self.line, radius=0.04, name="Nota dos eixos")
            self.tb(s, M + 0.25, ny + 0.08, cw - 0.6, 0.55, note, size=10.5, mins=8.5, color=self.ink, line=1.3)
        if not side:
            self.notes(s, d)
            return
        x0 = M + cw + 0.3
        sw = W - M - x0
        yy = y + 0.1
        mt_need = 0
        if d.get("metrics"):
            mt_ = d["metrics"]
            mt_need = 0.3 + (0.45 if mt_.get("title") else 0) + 0.5 * len(mt_.get("rows", [])[:4]) + (0.55 if mt_.get("note") else 0) + 0.1
        if d.get("insight"):
            ins = d["insight"]
            hh = (bottom - yy - mt_need - 0.25) if d.get("metrics") else (min(2.6, bottom - yy) if d.get("notes") else bottom - yy)
            self.insight(s, x0, yy, sw, hh, ins.get("label", "O QUE ISSO DIZ"), ins.get("text", ""), size=14.5)
            yy += hh + 0.25
        if d.get("metrics"):
            mt = d["metrics"]
            mh = max(mt_need, bottom - yy)
            self.box(s, x0, yy, sw, mh, fill="FAFBFD", line=self.line, radius=0.05, name="Métricas")
            iy = yy + 0.22
            if mt.get("title"):
                self.tb(s, x0 + 0.3, iy, sw - 0.5, 0.32, mt["title"], size=15, bold=True, color=self.ink, fit=False)
                iy += 0.45
            for r in mt.get("rows", [])[:4]:
                v = fmt(r.get("value"), r.get("format"), self.cur)
                self.tb(s, x0 + 0.3, iy, sw - 0.5, 0.45, f"{r.get('label','')}  =={v}==", size=17, fit=False)
                iy += 0.5
            if mt.get("note"):
                self.tb(s, x0 + 0.3, iy + 0.05, sw - 0.5, max(0.4, yy + mh - iy - 0.15), mt["note"], size=11, mins=9, italic=True, color=self.ink2)
        if d.get("notes") and not d.get("insight"):
            ns = d["notes"][:3]
            step = min(1.4, (bottom - yy) / len(ns))
            for i, n_ in enumerate(ns):
                n_ = n_ if isinstance(n_, dict) else {"text": str(n_)}
                self.icon(s, x0, yy + i * step, 0.45, n_.get("icon", str(i + 1)), self.c["b"] if n_.get("tone") == "bad" else self.c["dark"])
                if n_.get("title"):
                    self.tb(s, x0 + 0.65, yy + i * step, sw - 0.65, 0.35, n_["title"], size=15, bold=True, fit=False)
                self.tb(s, x0 + 0.65, yy + i * step + (0.38 if n_.get("title") else 0), sw - 0.65, step - 0.5, n_.get("text", ""), size=12.5, color=self.ink2)
        self.notes(s, d)

    def plans(self, d):
        """Cartões de plano: tag colorida, título, seções rotuladas (HIPÓTESE, AÇÃO…) e métrica no rodapé."""
        s = self.new()
        y = self.chrome(s, d)
        cards = d.get("cards", [])[:3]
        gap = 0.35
        cw = (W - 2 * M - gap * (len(cards) - 1)) / max(1, len(cards))
        chh = H - 0.6 - y
        for i, cd in enumerate(cards):
            x = M + i * (cw + gap)
            self.box(s, x, y, cw, chh, fill="FAFBFD", line=self.line, radius=0.04, name=f"Plano {cd.get('title','')}")
            tagc = (cd.get("tag_color") or [self.c["b"], self.c["a"], self.c["dark"]][i % 3]).lstrip("#")
            if cd.get("tag"):
                tw = min(cw * 0.5, 0.4 + len(cd["tag"]) * 0.11)
                t_ = self.box(s, x + 0.3, y + 0.3, tw, 0.36, fill=tagc, radius=None)
                self.label_in(t_, cd["tag"].upper(), size=11)
                if cd.get("meta"):
                    self.tb(s, x + 0.45 + tw, y + 0.3, cw - tw - 0.7, 0.36, cd["meta"], size=10.5, color=self.ink2, anchor="m", fit=False, markup=False)
            yy = y + 0.85
            self.tb(s, x + 0.3, yy, cw - 0.6, 0.42, cd.get("title", ""), size=19, mins=14, bold=True, color=self.ink)
            yy += 0.45
            if cd.get("subtitle"):
                self.tb(s, x + 0.3, yy, cw - 0.6, 0.32, cd["subtitle"], size=13, italic=True, color=self.ink2, fit=False)
                yy += 0.42
            self.hline(s, x + 0.3, yy, x + cw - 0.3, yy, self.line, 0.75)
            yy += 0.15
            secs = cd.get("sections", [])
            foot = cd.get("footer")
            avail = y + chh - yy - (0.55 if foot else 0.15)
            wts = [0.6 + len(plain(sec.get("text", ""))) / 110 for sec in secs]
            shs = [avail * wt / sum(wts) for wt in wts]
            # mesmo tamanho de letra em todas as seções do cartão
            fsz = min([fit_size(sec.get("text", ""), cw - 0.6, sh - 0.36, 13, 9) for sec, sh in zip(secs, shs)] or [13])
            for sec, sh in zip(secs, shs):
                self.tb(s, x + 0.3, yy, cw - 0.6, 0.24, sec.get("label", ""), size=10, bold=True, color=self.ink2, upper=True, fit=False, markup=False)
                self.tb(s, x + 0.3, yy + 0.28, cw - 0.6, sh - 0.36, sec.get("text", ""), size=fsz, fit=False, color=self.ink)
                yy += sh
            if foot:
                fb = self.box(s, x + 0.2, y + chh - 0.5, cw - 0.4, 0.36, fill=self.panel, radius=0.03)
                self.label_in(fb, plain(foot), size=11, color=self.ink, bold=False, align="l")
        self.notes(s, d)

    def pillars(self, d):
        s = self.new()
        y = self.chrome(s, d)
        items = d.get("items", [])[:6]
        n = len(items)
        per = 2 if n == 4 else min(3, n) if n else 1
        rows = math.ceil(n / per) if n else 1
        gap = 0.3
        cw = (W - 2 * M - gap * (per - 1)) / per
        ch = (H - 0.75 - y - gap * (rows - 1)) / rows
        for i, it in enumerate(items):
            r, cc = divmod(i, per)
            x, yy = M + cc * (cw + gap), y + r * (ch + gap)
            self.box(s, x, yy, cw, ch, fill=self.panel, radius=0.07, name=f"Pilar {it.get('title','')}")
            self.icon(s, x + cw - 0.85, yy + 0.3, 0.55, it.get("icon", "◆"), self.c["b"], radius=0.08)
            self.tb(s, x + 0.35, yy + 0.32, cw - 1.4, 0.42, it.get("title", ""), size=19, mins=13, bold=True, color=self.ink)
            self.tb(s, x + 0.35, yy + 0.78, cw - 1.4, 0.55, it.get("text", ""), size=13, mins=9.5, color=self.ink2)
            tags = it.get("tags", [])
            if tags:
                self.tb(s, x + 0.35, yy + ch - 0.25 - 0.3 * len(tags[:3]), cw - 0.7, 0.3 * len(tags[:3]) + 0.05,
                        "\n".join(t.upper() for t in tags[:3]), size=11, bold=True, color=self.c["b"], fit=False, markup=False)
        self.notes(s, d)

    def iconlist(self, d):
        s = self.new()
        y = self.chrome(s, d)
        panel = d.get("panel")
        lw = (W - 2 * M) * (0.56 if panel else 1.0)
        items = d.get("items", [])[:6]
        step = min(1.15, (H - 0.75 - y) / max(1, len(items)))
        for i, it in enumerate(items):
            yy = y + i * step
            self.icon(s, M, yy + 0.04, 0.46, it.get("icon", "check"), self.c["dark"], radius=0.08)
            self.tb(s, M + 0.7, yy, lw - 0.8, 0.34, it.get("title", ""), size=16, bold=True, color=self.ink, fit=False)
            self.tb(s, M + 0.7, yy + 0.36, lw - 0.8, step - 0.45, it.get("text", ""), size=13, mins=9.5, color=self.ink)
        if panel:
            px = W * 0.68
            self.box(s, px, 0, W - px, H, fill=self.c["b"], radius=None, name="Faixa")
            cx, cyy, cww = W * 0.55, H * 0.28, W * 0.37
            self.box(s, cx, cyy, cww, 2.6, fill="F7F3EC", radius=0.08, name="Destaque")
            self.tb(s, cx + 0.35, cyy + 0.35, cww - 0.7, 1.0, panel.get("title", ""), size=22, mins=14, bold=True, color=self.ink)
            self.tb(s, cx + 0.35, cyy + 1.4, cww - 0.7, 1.0, panel.get("text", ""), size=14, mins=10, color=self.ink)
        self.notes(s, d)

    def flow_row(self, s, x, y, w, steps, small=False):
        n = len(steps)
        sw = w / max(1, n)
        cols = [self.c["b"], self.c["a"], self.c["dark"], self.c["c"], self.c["b"], self.c["a"]]
        for i, st in enumerate(steps):
            st = st if isinstance(st, dict) else {"title": str(st)}
            cx = x + i * sw + sw / 2
            d_ = 0.36 if small else 0.7
            ic = ICONS.get(str(st.get("icon", "")).lower(), st.get("icon") or str(i + 1))
            if small:
                self.icon(s, cx - 0.2, y - 0.02, 0.4, st.get("icon", str(i + 1)), cols[i % 6], radius=None)
            else:
                self.icon(s, cx - d_ / 2, y, d_, st.get("icon", str(i + 1)), cols[i % 6], radius=None)
            lab = st.get("title", "")
            self.tb(s, x + i * sw, y + d_ + 0.12, sw, 0.35, lab, size=one_line(lab, sw - 0.05, 13 if small else 15, 10.5, 0.56), bold=True, color=self.ink, align="c", fit=False, markup=False)
            if st.get("text") and not small:
                self.tb(s, x + i * sw + 0.1, y + d_ + 0.5, sw - 0.2, 1.4, st["text"], size=12, color=self.ink2, align="c")
            if i < n - 1:
                self.tb(s, x + (i + 1) * sw - 0.15, (y + 0.02) if small else (y + d_ / 2 - 0.17), 0.3, 0.35, "→", size=14, color=self.ink2, align="c", fit=False, markup=False)

    def flow(self, d):
        s = self.new()
        y = self.chrome(s, d)
        self.flow_row(s, M, y + 0.4, W - 2 * M, d.get("steps", [])[:6])
        if d.get("insight"):
            ins = d["insight"]
            self.insight(s, M, H - 2.1, W - 2 * M, 1.4, ins.get("label", "O QUE ISSO DIZ"), ins.get("text", ""))
        self.notes(s, d)

    def points(self, d):
        """Texto de abertura com destaques + cartões numerados com barra colorida (ex.: 'Sobre este acompanhamento')."""
        s = self.new()
        y = self.chrome(s, d)
        if d.get("intro"):
            self.tb(s, M, y, W - 2 * M, 1.0, d["intro"], size=16, mins=12, color=self.ink, line=1.35)
            y += 1.15
        items = d.get("items", [])[:6]
        n = len(items)
        per = n if n <= 3 else (2 if n == 4 else 3)
        rows = math.ceil(n / per) if n else 1
        gap = 0.3
        cw = (W - 2 * M - gap * (per - 1)) / per
        ch = min(2.9 if rows == 1 else 2.2, (H - 0.7 - y - gap * (rows - 1)) / rows)
        cols = [self.c["a"], self.c["dark"], self.c["b"], self.c["c"]]
        for i, it in enumerate(items):
            it = it if isinstance(it, dict) else {"text": str(it)}
            r, cc = divmod(i, per)
            x, yy = M + cc * (cw + gap), y + r * (ch + gap)
            self.box(s, x, yy, cw, ch, fill="FAFBFD", line=self.line, radius=0.04, name=f"Cartão {i+1}")
            self.box(s, x, yy, 0.07, ch, fill=cols[i % 4], radius=None)
            self.tb(s, x + 0.35, yy + 0.25, 1, 0.4, str(it.get("number", i + 1)), size=22, bold=True, color=cols[i % 4], fit=False, markup=False)
            self.tb(s, x + 0.35, yy + 0.8, cw - 0.6, 0.4, it.get("title", ""), size=16, bold=True, color=self.ink, fit=False)
            self.tb(s, x + 0.35, yy + 1.25, cw - 0.6, ch - 1.4, it.get("text", ""), size=13, mins=9.5, color=self.ink2, line=1.3)
        self.notes(s, d)

    def compare(self, d):
        s = self.new()
        y = self.chrome(s, d)
        cw = (W - 2 * M - 0.4) / 2
        for k, side in enumerate(("left", "right")):
            b = d.get(side, {})
            x = M + k * (cw + 0.4)
            colr = [self.c["a"], self.c["b"]][k]
            self.box(s, x, y, cw, H - 0.7 - y, fill="FAFBFD", line=self.line, radius=0.04)
            hb = self.box(s, x, y, cw, 0.55, fill=colr, radius=None)
            self.label_in(hb, b.get("title", ""), size=16, align="l")
            hb.text_frame.margin_left = Inches(0.3)
            yy = y + 0.8
            for it in b.get("items", [])[:7]:
                self.box(s, x + 0.3, yy + 0.13, 0.09, 0.09, fill=colr, radius=None, oval=True)
                self.tb(s, x + 0.55, yy, cw - 0.85, 0.55, it, size=14, mins=10, color=self.ink)
                yy += 0.62
        self.notes(s, d)

    def closing(self, d):
        s = self.new(dark=True)
        self.network(s, W * 0.7, 0.45, 3.0, 2.0, "8EA4CC")
        y = 1.0
        if d.get("kicker"):
            self.tb(s, M + 0.1, y, 6, 0.3, d["kicker"], size=12, color="AEB9CC", fit=False, upper=True, markup=False)
            y += 0.4
        self.tb(s, M + 0.1, y, 7.5, 0.9, d.get("title", "Próximos passos"), size=40, mins=26, bold=True, font=self.head, color="FFFFFF", markup=False)
        y += 1.2
        items = d.get("items", [])[:4]
        if items:
            n = len(items)
            gap = 0.3
            cw = (W - 2 * M - gap * (n - 1)) / n
            ch = H - 0.8 - y - 0.3
            ch = min(ch, 2.5)
            yb = min(y + 0.5, H - 0.8 - ch)
            for i, it in enumerate(items):
                it = it if isinstance(it, dict) else {"text": str(it)}
                x = M + i * (cw + gap)
                self.box(s, x, yb, cw, ch, fill="FFFFFF", radius=0.06, alpha=8)
                self.tb(s, x + 0.3, yb + 0.25, 1, 0.45, f"{i+1:02d}", size=22, bold=True, color=tint(self.c["b"], 0.2), fit=False, markup=False)
                self.tb(s, x + 0.3, yb + 0.8, cw - 0.6, 0.45, it.get("title", ""), size=17, mins=12, bold=True, color="FFFFFF")
                self.tb(s, x + 0.3, yb + 1.3, cw - 0.6, ch - 1.45, it.get("text", ""), size=13, mins=9.5, color="D5DCE8")
        elif d.get("text"):
            self.tb(s, M + 0.1, y, 7, 2.5, d["text"], size=20, color="D5DCE8")
        self.notes(s, d)

    def check_layout(self):
        """Confere o que foi desenhado: texto que não cabe na caixa, que sai do slide ou que encosta em outro texto."""
        issues = []
        by = {}
        for it in self.placed:
            by.setdefault(it[0], []).append(it)
        for n, items in by.items():
            for (_, x, y, w, h, t, sz, ln, nl) in items:
                need = nl * sz * ln / 72
                if need > h + 0.12 and need > h * 1.25:
                    issues.append(f"slide {n}: \"{t[:40]}…\" precisa de ~{need:.1f}\" de altura e tem {h:.1f}\"; encurte o texto")
                if x < 0.2 or y < 0.05 or x + w > W - 0.15 or y + min(h, need) > H - 0.1:
                    issues.append(f"slide {n}: \"{t[:40]}…\" encosta na borda do slide")
            for i in range(len(items)):
                for j in range(i + 1, len(items)):
                    a, b = items[i], items[j]
                    ah = min(a[4], a[8] * a[6] * a[7] / 72)
                    bh = min(b[4], b[8] * b[6] * b[7] / 72)
                    ix = min(a[1] + a[3], b[1] + b[3]) - max(a[1], b[1])
                    iy = min(a[2] + ah, b[2] + bh) - max(a[2], b[2])
                    if ix > 0.15 and iy > 0.08 and ix * iy > 0.1 * min(a[3] * ah, b[3] * bh):
                        issues.append(f"slide {n}: \"{a[5][:30]}\" e \"{b[5][:30]}\" se sobrepõem; encurte um deles")
        seen = []
        for i_ in issues:
            if i_ not in seen:
                seen.append(i_)
        warnings.extend(seen[:15])

    def build(self, out):
        kinds = {
            "cover": self.cover, "capa": self.cover, "section": self.section, "secao": self.section,
            "agenda": self.agenda, "kpis": self.kpis, "numeros": self.kpis, "groups": self.groups, "grupos": self.groups,
            "stat": self.stat, "comparacao_numeros": self.stat, "table": self.table, "tabela": self.table,
            "chart": self.chart, "grafico": self.chart, "plans": self.plans, "planos": self.plans,
            "pillars": self.pillars, "pilares": self.pillars, "iconlist": self.iconlist, "lista": self.iconlist,
            "flow": self.flow, "fluxo": self.flow, "points": self.points, "topicos": self.points,
            "compare": self.compare, "comparacao": self.compare, "closing": self.closing, "fechamento": self.closing,
        }
        for i, d in enumerate(self.spec.get("slides", [])):
            t = str(d.get("type", "points")).lower()
            fn = kinds.get(t)
            if not fn:
                warnings.append(f"slide {i+1}: tipo '{t}' desconhecido; usei points")
                fn = self.points
            if str(d.get("title", "")).endswith("."):
                d["title"] = d["title"][:-1]
            try:
                fn(d)
            except Exception as e:  # um slide ruim não derruba o deck
                warnings.append(f"slide {i+1} ({t}): {e}")
        self.check_layout()
        self.prs.save(out)


def main():
    spec = json.load(open(sys.argv[1], encoding="utf-8"))
    deck = Deck(spec)
    deck.build(sys.argv[2])
    print(json.dumps({"ok": True, "slides": deck.n, "warnings": warnings}, ensure_ascii=False))


if __name__ == "__main__":
    main()
