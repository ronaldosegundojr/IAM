//! Geração de documentos com design: planilhas .xlsx (rust_xlsxwriter) e PDFs (HTML/CSS → Chrome/Edge headless).
//! As duas ferramentas compartilham as mesmas paletas de cores.

use crate::tools::{arg_str, Category, Tool, ToolCtx};
use crate::types::ToolSpec;
use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use rust_xlsxwriter::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
pub struct Palette {
    pub name: &'static str,
    pub primary: u32,
    pub secondary: u32,
    pub accent: u32,
    pub dark: u32,
    pub light: u32,
    pub zebra: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    pub series: [u32; 6],
}

pub const PALETTES: &[Palette] = &[
    Palette {
        name: "oceano",
        primary: 0x1F4E79,
        secondary: 0x2E75B6,
        accent: 0x00B0A8,
        dark: 0x0F2A43,
        light: 0xEAF2FA,
        zebra: 0xF5F9FD,
        border: 0xC9D9EA,
        text: 0x1E2A36,
        muted: 0x6B7C8F,
        series: [0x1F4E79, 0x2E75B6, 0x00B0A8, 0x7FB3E0, 0xF2A541, 0x8E6CC2],
    },
    Palette {
        name: "esmeralda",
        primary: 0x0B6E4F,
        secondary: 0x18A374,
        accent: 0xF4B942,
        dark: 0x073B2A,
        light: 0xE7F5EF,
        zebra: 0xF4FAF7,
        border: 0xC4E3D5,
        text: 0x1B2B24,
        muted: 0x5F7A6E,
        series: [0x0B6E4F, 0x18A374, 0xF4B942, 0x6CC4A1, 0x2D3E50, 0xE0703A],
    },
    Palette {
        name: "grafite",
        primary: 0x2B2D42,
        secondary: 0x4A4E69,
        accent: 0xEF233C,
        dark: 0x1A1B29,
        light: 0xEDEEF2,
        zebra: 0xF6F6F9,
        border: 0xD3D5DE,
        text: 0x22232F,
        muted: 0x6E7182,
        series: [0x2B2D42, 0xEF233C, 0x8D99AE, 0x4A4E69, 0xF2A541, 0x2A9D8F],
    },
    Palette {
        name: "corporativo",
        primary: 0x003A70,
        secondary: 0x0066B3,
        accent: 0xFFB81C,
        dark: 0x00264A,
        light: 0xE6EEF6,
        zebra: 0xF3F7FB,
        border: 0xBFD0E2,
        text: 0x1A2533,
        muted: 0x5C6B7C,
        series: [0x003A70, 0x0066B3, 0xFFB81C, 0x7AA7D6, 0x5B8C5A, 0xC8553D],
    },
    Palette {
        name: "terra",
        primary: 0x7A3E2B,
        secondary: 0xB8653F,
        accent: 0xD9A441,
        dark: 0x4A2418,
        light: 0xF7EEE7,
        zebra: 0xFBF6F2,
        border: 0xE6D2C3,
        text: 0x2E211B,
        muted: 0x86705F,
        series: [0x7A3E2B, 0xB8653F, 0xD9A441, 0x6B8F71, 0x3E5C76, 0xA05C7B],
    },
    Palette {
        name: "violeta",
        primary: 0x4B2E83,
        secondary: 0x7B52C7,
        accent: 0x22B8CF,
        dark: 0x2C1A4D,
        light: 0xF0EBF9,
        zebra: 0xF8F5FC,
        border: 0xD9CCEE,
        text: 0x241B33,
        muted: 0x6F6382,
        series: [0x4B2E83, 0x7B52C7, 0x22B8CF, 0xF08A5D, 0xB8DE6F, 0xE84A5F],
    },
    Palette {
        name: "mono",
        primary: 0x222222,
        secondary: 0x555555,
        accent: 0x0A84FF,
        dark: 0x111111,
        light: 0xF0F0F0,
        zebra: 0xF8F8F8,
        border: 0xDDDDDD,
        text: 0x1A1A1A,
        muted: 0x777777,
        series: [0x222222, 0x0A84FF, 0x888888, 0x34C759, 0xFF9F0A, 0xFF375F],
    },
];

pub fn palette(name: Option<&str>) -> Palette {
    let n = name.unwrap_or("oceano").to_lowercase();
    *PALETTES
        .iter()
        .find(|p| p.name == n)
        .unwrap_or(&PALETTES[0])
}

fn hex(c: u32) -> String {
    format!("#{c:06X}")
}

fn out_path(ctx: &ToolCtx, a: &Value, ext: &str) -> Result<PathBuf> {
    let mut p = ctx.resolve(arg_str(a, "path")?);
    if p.extension()
        .map(|e| e.to_string_lossy().to_lowercase() != ext)
        .unwrap_or(true)
    {
        p.set_extension(ext);
    }
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    Ok(p)
}

// ======================= XLSX =======================

fn num_format(kind: &str, currency: &str) -> Option<String> {
    Some(match kind {
        "integer" | "int" => "#,##0".into(),
        "decimal" | "number" => "#,##0.00".into(),
        "currency" | "money" | "moeda" => {
            format!("\"{currency}\" #,##0.00;[Red]-\"{currency}\" #,##0.00")
        }
        "percent" | "pct" => "0.0%".into(),
        "date" | "data" => "dd/mm/yyyy".into(),
        "datetime" => "dd/mm/yyyy hh:mm".into(),
        "text" | "" => return None,
        other => other.into(), // formato Excel literal
    })
}

fn col_letter(mut c: u16) -> String {
    let mut s = String::new();
    c += 1;
    while c > 0 {
        let r = (c - 1) % 26;
        s.insert(0, (b'A' + r as u8) as char);
        c = (c - 1) / 26;
    }
    s
}

pub fn build_xlsx(spec: &Value, out: &Path) -> Result<String> {
    let pal = palette(spec["palette"].as_str());
    let currency = spec["currency"].as_str().unwrap_or("R$");
    let font = spec["font"].as_str().unwrap_or("Calibri");
    let mut wb = Workbook::new();
    let sheets = spec["sheets"]
        .as_array()
        .cloned()
        .ok_or_else(|| anyhow!("spec.sheets (lista) é obrigatório"))?;
    let mut summary = vec![];
    for (si, sh) in sheets.iter().enumerate() {
        let name = sh["name"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| format!("Planilha{}", si + 1));
        let cols = sh["columns"].as_array().cloned().unwrap_or_default();
        let rows = sh["rows"].as_array().cloned().unwrap_or_default();
        let ncols = cols.len().max(
            rows.iter()
                .map(|r| r.as_array().map(|a| a.len()).unwrap_or(0))
                .max()
                .unwrap_or(0),
        ) as u16;
        let ws = wb.add_worksheet();
        ws.set_name(&name)?;
        ws.set_screen_gridlines(sh["gridlines"].as_bool().unwrap_or(false));
        let base = Format::new()
            .set_font_name(font)
            .set_font_size(10.5)
            .set_font_color(Color::RGB(pal.text));
        let mut r: u32 = 0;
        // título e subtítulo
        if let Some(t) = sh["title"].as_str().or(if si == 0 {
            spec["title"].as_str()
        } else {
            None
        }) {
            let f = Format::new()
                .set_font_name(font)
                .set_bold()
                .set_font_size(18)
                .set_font_color(Color::RGB(pal.primary))
                .set_align(FormatAlign::VerticalCenter);
            ws.merge_range(r, 0, r, ncols.saturating_sub(1), t, &f)?;
            ws.set_row_height(r, 30)?;
            r += 1;
            if let Some(st) = sh["subtitle"].as_str() {
                let f = Format::new()
                    .set_font_name(font)
                    .set_italic()
                    .set_font_size(10)
                    .set_font_color(Color::RGB(pal.muted));
                ws.merge_range(r, 0, r, ncols.saturating_sub(1), st, &f)?;
                r += 1;
            }
            // faixa de destaque
            let band = Format::new().set_background_color(Color::RGB(pal.accent));
            for c in 0..ncols.max(1) {
                ws.write_blank(r, c, &band)?;
            }
            ws.set_row_height(r, 4)?;
            r += 2;
        }
        let header_row = r;
        let hdr = Format::new()
            .set_font_name(font)
            .set_bold()
            .set_font_size(10.5)
            .set_font_color(Color::White)
            .set_background_color(Color::RGB(pal.primary))
            .set_align(FormatAlign::Center)
            .set_align(FormatAlign::VerticalCenter)
            .set_text_wrap()
            .set_border_bottom(FormatBorder::Medium)
            .set_border_bottom_color(Color::RGB(pal.dark));
        let mut kinds = vec![];
        for (ci, c) in cols.iter().enumerate() {
            let (h, k, w) = match c {
                Value::String(s) => (s.clone(), "".to_string(), None),
                _ => (
                    c["header"].as_str().unwrap_or("").to_string(),
                    c["format"].as_str().unwrap_or("").to_string(),
                    c["width"].as_f64(),
                ),
            };
            ws.write_string_with_format(r, ci as u16, &h, &hdr)?;
            let auto = rows
                .iter()
                .map(|row| {
                    row.get(ci)
                        .map(|v| v.to_string().chars().count())
                        .unwrap_or(0)
                })
                .max()
                .unwrap_or(0)
                .max(h.chars().count()) as f64;
            // números formatados ganham separadores, símbolo de moeda e espaço para o total
            let extra = match k.as_str() {
                "currency" | "money" | "moeda" => currency.len() as f64 + 7.0,
                "integer" | "int" | "decimal" | "number" => 4.0,
                "date" | "data" => 3.0,
                "datetime" => 8.0,
                _ => 2.0,
            };
            ws.set_column_width(
                ci as u16,
                w.unwrap_or((auto * 1.1 + extra).clamp(8.0, 60.0)),
            )?;
            kinds.push(k);
        }
        if !cols.is_empty() {
            ws.set_row_height(r, 24)?;
            r += 1;
        }
        let first_data = r;
        let zebra = sh["zebra"].as_bool().unwrap_or(true);
        for (ri, row) in rows.iter().enumerate() {
            let cells = row.as_array().cloned().unwrap_or_default();
            for (ci, v) in cells.iter().enumerate() {
                let kind = kinds.get(ci).map(String::as_str).unwrap_or("");
                let mut f = base
                    .clone()
                    .set_border_bottom(FormatBorder::Thin)
                    .set_border_bottom_color(Color::RGB(pal.border));
                if zebra && ri % 2 == 1 {
                    f = f.set_background_color(Color::RGB(pal.zebra));
                }
                if let Some(nf) = num_format(kind, currency) {
                    f = f.set_num_format(&nf);
                }
                let c = ci as u16;
                match v {
                    Value::Number(n) => {
                        ws.write_number_with_format(r, c, n.as_f64().unwrap_or(0.0), &f)?;
                    }
                    Value::Bool(b) => {
                        ws.write_boolean_with_format(r, c, *b, &f)?;
                    }
                    Value::Null => {
                        ws.write_blank(r, c, &f)?;
                    }
                    Value::String(s) if s.starts_with('=') => {
                        ws.write_formula_with_format(r, c, s.as_str(), &f)?;
                    }
                    Value::String(s) if kind == "date" || kind == "data" || kind == "datetime" => {
                        match ExcelDateTime::parse_from_str(s) {
                            Ok(d) => {
                                ws.write_datetime_with_format(r, c, &d, &f)?;
                            }
                            Err(_) => {
                                ws.write_string_with_format(r, c, s, &f)?;
                            }
                        }
                    }
                    Value::String(s) => {
                        ws.write_string_with_format(r, c, s, &f)?;
                    }
                    other => {
                        ws.write_string_with_format(r, c, other.to_string(), &f)?;
                    }
                }
            }
            r += 1;
        }
        let last_data = r.saturating_sub(1);
        // linha de totais
        if let Some(t) = sh["totals"].as_object() {
            if !rows.is_empty() {
                let tf = Format::new()
                    .set_font_name(font)
                    .set_bold()
                    .set_font_color(Color::RGB(pal.dark))
                    .set_background_color(Color::RGB(pal.light))
                    .set_border_top(FormatBorder::Double)
                    .set_border_top_color(Color::RGB(pal.primary));
                for c in 0..ncols {
                    ws.write_blank(r, c, &tf)?;
                }
                ws.write_string_with_format(
                    r,
                    0,
                    sh["totals_label"].as_str().unwrap_or("Total"),
                    &tf,
                )?;
                for (ci, c) in cols.iter().enumerate() {
                    let h = c["header"].as_str().or(c.as_str()).unwrap_or("");
                    if let Some(func) = t.get(h).and_then(|x| x.as_str()) {
                        let fname = match func {
                            "sum" | "soma" => "SUM",
                            "average" | "avg" | "media" | "média" => "AVERAGE",
                            "min" => "MIN",
                            "max" => "MAX",
                            "count" => "COUNTA",
                            _ => "SUM",
                        };
                        let l = col_letter(ci as u16);
                        let mut f = tf.clone();
                        if let Some(nf) =
                            num_format(kinds.get(ci).map(String::as_str).unwrap_or(""), currency)
                        {
                            f = f.set_num_format(&nf);
                        }
                        // valor já calculado, para visualizadores que não recalculam fórmulas
                        let nums: Vec<f64> = rows
                            .iter()
                            .filter_map(|row| row.get(ci).and_then(|v| v.as_f64()))
                            .collect();
                        let res = match fname {
                            "SUM" => nums.iter().sum::<f64>(),
                            "AVERAGE" => nums.iter().sum::<f64>() / (nums.len().max(1) as f64),
                            "MIN" => nums.iter().cloned().fold(f64::MAX, f64::min),
                            "MAX" => nums.iter().cloned().fold(f64::MIN, f64::max),
                            _ => rows.len() as f64,
                        };
                        let formula = Formula::new(format!(
                            "={fname}({l}{}:{l}{})",
                            first_data + 1,
                            last_data + 1
                        ))
                        .set_result(res.to_string());
                        ws.write_formula_with_format(r, ci as u16, formula, &f)?;
                    }
                }
                r += 1;
            }
        }
        if !cols.is_empty() && !rows.is_empty() {
            if sh["autofilter"].as_bool().unwrap_or(true) {
                ws.autofilter(header_row, 0, last_data, ncols - 1)?;
            }
            if sh["freeze_header"].as_bool().unwrap_or(true) {
                ws.set_freeze_panes(
                    first_data,
                    sh["freeze_columns"].as_u64().unwrap_or(0) as u16,
                )?;
            }
        }
        // formatação condicional
        for cf in sh["conditional"].as_array().cloned().unwrap_or_default() {
            let Some(ci) = cols
                .iter()
                .position(|c| c["header"].as_str().or(c.as_str()) == cf["column"].as_str())
            else {
                continue;
            };
            let c = ci as u16;
            match cf["type"].as_str().unwrap_or("data_bar") {
                "color_scale" => {
                    let s = ConditionalFormat3ColorScale::new()
                        .set_minimum_color(Color::RGB(0xF8696B))
                        .set_midpoint_color(Color::RGB(0xFFEB84))
                        .set_maximum_color(Color::RGB(0x63BE7B));
                    ws.add_conditional_format(first_data, c, last_data, c, &s)?;
                }
                "icons" => {
                    let s = ConditionalFormatIconSet::new()
                        .set_icon_type(ConditionalFormatIconType::ThreeArrows);
                    ws.add_conditional_format(first_data, c, last_data, c, &s)?;
                }
                "negative_red" => {
                    let s = ConditionalFormatCell::new()
                        .set_rule(ConditionalFormatCellRule::LessThan(0))
                        .set_format(
                            Format::new()
                                .set_font_color(Color::RGB(0xC00000))
                                .set_bold(),
                        );
                    ws.add_conditional_format(first_data, c, last_data, c, &s)?;
                }
                _ => {
                    let s =
                        ConditionalFormatDataBar::new().set_fill_color(Color::RGB(pal.secondary));
                    ws.add_conditional_format(first_data, c, last_data, c, &s)?;
                }
            }
        }
        // gráficos
        let mut chart_row = header_row;
        for (k, ch) in sh["charts"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            let ty = match ch["type"].as_str().unwrap_or("column") {
                "bar" => ChartType::Bar,
                "line" => ChartType::Line,
                "pie" => ChartType::Pie,
                "doughnut" | "donut" => ChartType::Doughnut,
                "area" => ChartType::Area,
                "scatter" => ChartType::Scatter,
                "stacked" => ChartType::ColumnStacked,
                _ => ChartType::Column,
            };
            let find = |h: &str| {
                cols.iter()
                    .position(|c| c["header"].as_str().or(c.as_str()) == Some(h))
                    .map(|i| i as u16)
            };
            let cat = ch["categories"].as_str().and_then(find).unwrap_or(0);
            let vals: Vec<u16> = match &ch["values"] {
                Value::Array(a) => a
                    .iter()
                    .filter_map(|x| x.as_str())
                    .filter_map(find)
                    .collect(),
                Value::String(s) => find(s).into_iter().collect(),
                _ => vec![],
            };
            if vals.is_empty() || rows.is_empty() {
                continue;
            }
            let mut chart = Chart::new(ty);
            for (n, vc) in vals.iter().enumerate() {
                let color = pal.series[n % 6];
                let s = chart
                    .add_series()
                    .set_categories((name.as_str(), first_data, cat, last_data, cat))
                    .set_values((name.as_str(), first_data, *vc, last_data, *vc))
                    .set_name((name.as_str(), header_row, *vc));
                if matches!(ty, ChartType::Pie | ChartType::Doughnut) {
                    let pts: Vec<ChartPoint> = (0..rows.len())
                        .map(|i| {
                            ChartPoint::new().set_format(ChartFormat::new().set_solid_fill(
                                ChartSolidFill::new().set_color(Color::RGB(pal.series[i % 6])),
                            ))
                        })
                        .collect();
                    s.set_points(&pts);
                } else if matches!(ty, ChartType::Line | ChartType::Scatter) {
                    s.set_format(
                        ChartFormat::new().set_line(
                            ChartLine::new()
                                .set_color(Color::RGB(color))
                                .set_width(2.25),
                        ),
                    );
                } else {
                    s.set_format(
                        ChartFormat::new()
                            .set_solid_fill(ChartSolidFill::new().set_color(Color::RGB(color))),
                    );
                }
            }
            if let Some(t) = ch["title"].as_str() {
                chart.title().set_name(t);
            }
            chart.set_style(2);
            chart.legend().set_position(ChartLegendPosition::Bottom);
            if vals.len() == 1 && !matches!(ty, ChartType::Pie | ChartType::Doughnut) {
                chart.legend().set_hidden();
            }
            chart
                .set_width(ch["width"].as_u64().unwrap_or(560) as u32)
                .set_height(ch["height"].as_u64().unwrap_or(320) as u32);
            let (pr, pc) = match ch["position"].as_str() {
                Some(cell) => {
                    let letters: String = cell
                        .chars()
                        .take_while(|c| c.is_ascii_alphabetic())
                        .collect();
                    let num: u32 = cell[letters.len()..].parse().unwrap_or(1);
                    let col = letters
                        .to_uppercase()
                        .chars()
                        .fold(0u16, |acc, ch| acc * 26 + (ch as u16 - 64))
                        - 1;
                    (num - 1, col)
                }
                None => (chart_row, ncols + 1),
            };
            ws.insert_chart(pr, pc, &chart)?;
            chart_row = pr + 18;
            let _ = k;
        }
        // notas
        let mut nr = r + 1;
        for n in sh["notes"].as_array().cloned().unwrap_or_default() {
            let f = Format::new()
                .set_font_name(font)
                .set_italic()
                .set_font_size(9)
                .set_font_color(Color::RGB(pal.muted));
            ws.write_string_with_format(nr, 0, n.as_str().unwrap_or(""), &f)?;
            nr += 1;
        }
        ws.set_landscape();
        ws.set_paper_size(9);
        ws.set_print_fit_to_pages(1, 0);
        if !cols.is_empty() {
            ws.set_repeat_rows(header_row, header_row)?;
        }
        summary.push(format!("{name}: {} linhas × {} colunas", rows.len(), ncols));
    }
    wb.save(out)
        .with_context(|| format!("não consegui salvar {}", out.display()))?;
    Ok(summary.join("; "))
}

pub struct CreateXlsx;

#[async_trait]
impl Tool for CreateXlsx {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "create_xlsx".into(),
            description: "Cria uma planilha Excel (.xlsx) profissional: abas com papéis (painel, resumos, dados, premissas, sobre), fórmulas vivas, tabela do Excel com filtro, \
                entrada em azul/fórmula em preto, formatos brasileiros, totais com SUBTOTAL, gráficos e uma aba Sobre com fonte e legenda. Bases longas: gere um CSV/JSON (ou use um existente) \
                e passe em rows_from; não coloque milhares de linhas no JSON. Leia a skill planilhas-design. NÃO escreva openpyxl. \
                Abas (type): data{name,title,subtitle,columns:[{header,format,input,formula:'={Qtd}*{Preço}',total:'sum|avg|count|none',options,width}],rows ou rows_from,conditional:[{column,type:data_bar|color_scale|icons|delta|negative_red|highlight}],charts,notes} · \
                data também aceita style:'monitor' (faixas na cor da marca, para tabelas de acompanhamento). \
                summary{name,from,by,values:[{column,agg:sum|count|avg|min|max,format,label}],share_of,sort,top,period:'month' (by = coluna de data; série mensal para tendência),growth:true (coluna vs anterior),chart:{type,title}} (fórmulas SUMIFS/COUNTIFS) · \
                inputs{name,items:[{label,name,value,format,unit,note}]} (cada item vira um nome usável nas fórmulas, ex.: =B6*(1-imposto)) · \
                dashboard{theme:claro|escuro|grafite|navy,eyebrow,title (conclusão),subtitle,period,kpis:[{label,sheet,column,agg ou formula/value,format,delta,good,compare,note,highlight,icon (lucide),spark:{sheet,column,type:line|column}}], \
                widgets:[{type:'chart',title,subtitle,span (3-12; 12 = largura toda),rows,chart:{sheet,type:column|bar|line|pie|stacked (area e doughnut viram line e pie, salvo compat:false),categories,values,highlight:'first|last|max'}} | \
                {type:'ranking',title,sheet (resumo),value,top} | {type:'funnel',title,steps:[{label,value ou formula}]} | {type:'table',title,sheet,columns,top} | {type:'insight',title,items:[{text,tone:pos|neg|info}]}]}. \
                Grade de 12 unidades: widgets se encaixam em linhas (8+4, 6+6, 4+4+4). Gráficos e minigráficos leem das abas de resumo, então crie os resumos antes. \
                Formatos: text, integer, decimal, currency, currency0, percent (0-1), percent2, delta, delta_pct (▲/▼), date, datetime, month, multiple. Nível da planilha: palette, colors, theme, title, source, period, purpose, notes. \
                O painel NÃO cria dados: inclua no mesmo spec as abas data/summary que ele referencia; cada aba pedida precisa ser criada. O IAM rejeita o arquivo se uma aba de dados/resumo falhar, se uma aba de dados ficar sem linhas ou se o painel apontar para uma aba inexistente. summary exige from/by/values; widgets e gráficos ficam no dashboard, não no summary."
                .into(),
            parameters: json!({"type":"object","properties":{
                "path":{"type":"string"},
                "palette":{"type":"string"},
                "colors":{"type":"object"},
                "theme":{"type":"string","enum":["claro","escuro","grafite","navy"],"description":"Visual do painel"},
                "title":{"type":"string"},"source":{"type":"string"},"period":{"type":"string"},"purpose":{"type":"string"},
                "notes":{"type":"array","items":{"type":"string"}},
                "currency":{"type":"string","description":"Símbolo da moeda (padrão R$)"},
                "sheets":{"type":"array","items":{"type":"object","properties":{
                    "type":{"type":"string","enum":["data","summary","inputs","dashboard"]},
                    "name":{"type":"string"},"title":{"type":"string"},"subtitle":{"type":"string"},
                    "columns":{"type":"array","items":{"type":"object"}},
                    "rows":{"type":"array","items":{"type":"array"}},
                    "rows_from":{"type":"string","description":"Caminho de CSV/JSON/XLSX com a base (para muitas linhas)"},
                    "kpis":{"type":"array","items":{"type":"object"}},
                    "widgets":{"type":"array","items":{"type":"object"}}
                }}}
            },"required":["path","sheets"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Write
    }
    fn subject(&self, a: &Value) -> String {
        a["path"].as_str().unwrap_or("").into()
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let out = out_path(ctx, &a, "xlsx")?;
        // gerador completo (openpyxl): painel, resumos com fórmulas, bases longas, premissas, aba Sobre
        let has_py = crate::deps::python().is_some();
        let cfg = ctx.cfg.clone();
        let openpyxl = has_py
            && tokio::task::spawn_blocking(move || {
                crate::deps::find("openpyxl").map(|d| crate::deps::installed(&cfg, d)).unwrap_or(false)
            })
            .await
            .unwrap_or(false);
        if openpyxl {
            let mut spec = a.clone();
            spec["base_dir"] = json!(ctx.cwd.display().to_string());
            let (_, warns) = run_generator(XLSX_PY, "iam_xlsx.py", "openpyxl", "openpyxl", &spec, &out).await?;
            let n = a["sheets"].as_array().map(|v| v.len()).unwrap_or(0) as u64;
            return Ok(generated_msg("Planilha criada", &out, n, if n == 1 { "aba pedida" } else { "abas pedidas" }, &warns));
        }
        let o2 = out.clone();
        let s = tokio::task::spawn_blocking(move || build_xlsx(&a, &o2)).await??;
        Ok(format!(
            "Planilha criada (modo simples): {} ({s}). Para painel, resumos com fórmulas, premissas e bases longas, instale o openpyxl com install_dependency name=\"openpyxl\" e gere de novo.\nPróximo passo: rode preview_document neste arquivo.",
            out.display()
        ))
    }
}

// ======================= PPTX =======================

/// Gerador em Python (python-pptx) embutido no binário; gravado em ~/.iam/bin na primeira vez.
const PPTX_PY: &str = include_str!("../assets/pptx/iam_pptx.py");


pub struct CreatePptx;

#[async_trait]
impl Tool for CreatePptx {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "create_pptx".into(),
            description: "Cria uma apresentação PowerPoint (.pptx) profissional a partir de uma descrição em JSON: o IAM cuida de layout, alinhamento, paleta, \
                gráficos NATIVOS editáveis, ícones e números no formato brasileiro, e confere se o texto coube. NÃO escreva scripts python-pptx/matplotlib: use esta ferramenta e leia a skill apresentacoes-design. \
                Todo slide de conteúdo aceita: title (a CONCLUSÃO do slide), subtitle (métrica, período e base de comparação), eyebrow (tag acima do título), source (fonte no rodapé), speaker. \
                Tipos: cover{kicker,title,objective,heading,subheading,items:[{icon,text}],flow:[{icon,title}]} ou cover{variant:'dark',kicker,title,subtitle,note} · \
                section{kicker,title,pill,subtitle} · agenda{objective:{label,text},columns:[{title,subtitle,items}]} · \
                kpis{items:[{label,value,format,dec,delta,good:'up'|'down',compare,highlight,rows:[{label,value}]}],text ou insight:{label,text}} (até 8) · \
                groups{groups:[{title,metrics:[{label,value,format,delta}]}],insights:[{label,text}],footnote} · stat{numbers:[{value,format,label,note}],items:[{icon,title,text}]} · \
                table{columns:[{header,format:text|integer|currency|percent|decimal|delta|comment,bold,muted,good}],rows (célula pode ser {value,delta}),insight,footnote} (até 12 linhas) · \
                chart{chart:{kind:column|bar|line|area|pie|doughnut|stacked|stacked_bar,categories,series:[{name,values}],format,sort,highlight},insight,metrics:{title,rows,note},notes,axis_note} · \
                plans{cards:[{tag,meta,title,subtitle,sections:[{label,text}],footer}]} (2-3) · pillars{items:[{icon,title,text,tags}]} · iconlist{items:[{icon,title,text}],panel:{title,text}} · \
                flow{steps:[{icon,title,text}],insight} · points{intro,items:[{title,text}]} · compare{left:{title,items},right:{title,items}} · closing{kicker,title,items:[{title,text}]}. \
                Nível do deck: palette (analytics, vermelho, oceano, floresta, esmeralda, grafite, corporativo, terra, violeta, coral, vinho, mono) ou colors {a,b,c,dark} da marca; \
                brand {name,tagline}; footer; period; classification. Ícones: busca, dados, crescimento, alvo, check, alerta, pessoa, grupo, lab, escala, diamante, estrela, celular, web, \
                relogio, casa, bandeira, config, raio, doc, carrinho, cadeado, olho, email, dinheiro, lampada, lista, ciclo, coracao. \
                Texto aceita **negrito**, ==destaque na cor da marca==, {+12%} verde e {-3%} vermelho."
                .into(),
            parameters: json!({"type":"object","properties":{
                "path":{"type":"string"},
                "palette":{"type":"string"},
                "title":{"type":"string"},
                "footer":{"type":"string","description":"Texto do rodapé (ex.: 'Empresa · Fonte: GA4')"},
                "period":{"type":"string","description":"Período no canto inferior direito"},
                "classification":{"type":"string","description":"Ex.: Restricted, Confidencial"},
                "brand":{"type":"object","properties":{"name":{"type":"string"},"tagline":{"type":"string"}}},
                "colors":{"type":"object","description":"Cores da marca em hex: {a, b, c, dark}"},
                "currency":{"type":"string","description":"Símbolo da moeda (padrão R$)"},
                "slides":{"type":"array","items":{"type":"object","properties":{"type":{"type":"string"},"title":{"type":"string"}},"required":["type"]}}
            },"required":["path","slides"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Write
    }
    fn subject(&self, a: &Value) -> String {
        a["path"].as_str().unwrap_or("").into()
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let out = out_path(ctx, &a, "pptx")?;
        let (n, warns) = run_generator(PPTX_PY, "iam_pptx.py", "python-pptx", "pptx", &a, &out).await?;
        Ok(generated_msg("Apresentação criada", &out, n, "slides", &warns))
    }
}

/// Mensagem padrão de arquivo gerado: avisos do gerador + lembrete da revisão visual.
pub fn generated_msg(what: &str, out: &Path, n: u64, unit: &str, warns: &[String]) -> String {
    let mut m = format!("{what}: {} ({n} {unit}).", out.display());
    if !warns.is_empty() {
        m.push_str(&format!(
            "\nAVISOS DE LAYOUT (corrija na descrição e gere de novo, encurtando textos ou dividindo slides/blocos):\n- {}",
            warns.join("\n- ")
        ));
    }
    m.push_str("\nPróximo passo: rode preview_document neste arquivo para a revisão visual antes de entregar.");
    m
}

/// Roda um gerador Python embutido (pptx/docx) com a descrição JSON. Devolve (itens, avisos).
pub async fn run_generator(script_src: &str, script_name: &str, module: &str, py_import: &str, a: &Value, out: &Path) -> Result<(u64, Vec<String>)> {
    let py = crate::deps::python().ok_or_else(|| anyhow!(crate::deps::missing_msg("python")))?;
    let bin = crate::config::iam_home().join("bin");
    std::fs::create_dir_all(&bin)?;
    let script = bin.join(script_name);
    if std::fs::read_to_string(&script).map(|s| s != script_src).unwrap_or(true) {
        std::fs::write(&script, script_src)?;
    }
    let icons = ensure_icons();
    let spec = std::env::temp_dir().join(format!("iam-gen-{}.json", &uuid::Uuid::new_v4().simple().to_string()[..8]));
    std::fs::write(&spec, serde_json::to_vec(a)?)?;
    let mut c = tokio::process::Command::new(py);
    c.arg(&script).arg(&spec).arg(out)
        .env("IAM_ICONS", icons.map(|p| p.display().to_string()).unwrap_or_default())
        .env("IAM_SOFFICE", crate::deps::soffice().map(|p| p.display().to_string()).unwrap_or_default())
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        c.creation_flags(0x08000000);
    }
    let o = tokio::time::timeout(std::time::Duration::from_secs(300), c.output()).await
        .map_err(|_| anyhow!("o gerador passou de 5 minutos"))??;
    let _ = std::fs::remove_file(&spec);
    let stdout = String::from_utf8_lossy(&o.stdout);
    let stderr = String::from_utf8_lossy(&o.stderr);
    if !o.status.success() {
        if stderr.contains(&format!("No module named '{py_import}'")) {
            bail!(crate::deps::missing_msg(module));
        }
        if stderr.contains("No module named 'PIL'") {
            bail!(crate::deps::missing_msg(module));
        }
        bail!("o gerador falhou: {}", crate::types::truncate(stderr.trim(), 1500));
    }
    let r: Value = stdout.lines().rev().find_map(|l| serde_json::from_str(l).ok()).unwrap_or_default();
    let warns = r["warnings"].as_array().map(|w| w.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    Ok((r["slides"].as_u64().or(r["blocks"].as_u64()).unwrap_or(0), warns))
}

const DOCX_PY: &str = include_str!("../assets/docx/iam_docx.py");
const XLSX_PY: &str = include_str!("../assets/xlsx/iam_xlsx.py");

/// Ícones Lucide (licença ISC) em PNG branco, embutidos e extraídos em ~/.iam/assets/icons.
const ICONS_ZIP: &[u8] = include_bytes!("../assets/icons.zip");

pub fn ensure_icons() -> Option<PathBuf> {
    let dir = crate::config::iam_home().join("assets").join("icons");
    let stamp = dir.join(".versao");
    let ver = ICONS_ZIP.len().to_string();
    if std::fs::read_to_string(&stamp).map(|v| v == ver).unwrap_or(false) {
        return Some(dir);
    }
    std::fs::create_dir_all(&dir).ok()?;
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(ICONS_ZIP)).ok()?;
    for i in 0..z.len() {
        let mut f = z.by_index(i).ok()?;
        let name = f.enclosed_name()?.file_name()?.to_owned();
        let mut out = std::fs::File::create(dir.join(name)).ok()?;
        std::io::copy(&mut f, &mut out).ok()?;
    }
    std::fs::write(&stamp, ver).ok()?;
    Some(dir)
}

pub struct CreateDocx;

#[async_trait]
impl Tool for CreateDocx {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "create_docx".into(),
            description: "Cria um documento Word (.docx) profissional a partir de blocos: capa em página própria, títulos (h1/h2/h3, numeração opcional), \
                parágrafos, listas, caixas 'O QUE ISSO DIZ', linha de números grandes (kpis), tabelas com cabeçalho escuro e variações coloridas, citações, imagens e quebras de página. \
                Rodapé com fonte e número da página. Use para relatórios, propostas, atas, contratos simples e manuais. Leia a skill documentos-word. \
                Blocos: cover{kicker,title,subtitle,meta_items:[{label,text}]} · h1/h2/h3{text,eyebrow,subtitle} · p{text} · bullets{items} · numbers{items} · \
                callout{label,text,color:'a'|'b'} · kpis{items:[{label,value,format,delta,good,compare,highlight}]} (até 4) · \
                table{caption,columns:[{header,format:text|currency|percent|integer|decimal|delta|comment,bold,muted}],rows,total,note} · quote{text,author} · image{path,caption} · pagebreak. \
                Texto aceita **negrito**, ==destaque na cor da marca==, {+12%} verde, {-3%} vermelho, _itálico_."
                .into(),
            parameters: json!({"type":"object","properties":{
                "path":{"type":"string"},
                "palette":{"type":"string","description":"analytics, vermelho, oceano, floresta, esmeralda, grafite, corporativo, terra, violeta, vinho, mono"},
                "colors":{"type":"object","description":"Cores da marca do usuário: {a, b, dark} em hex"},
                "title":{"type":"string"},"footer":{"type":"string"},
                "brand":{"type":"object","properties":{"name":{"type":"string"},"tagline":{"type":"string"}}},
                "numbered":{"type":"boolean"},"landscape":{"type":"boolean"},
                "blocks":{"type":"array","items":{"type":"object","properties":{"type":{"type":"string"}},"required":["type"]}}
            },"required":["path","blocks"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Write
    }
    fn subject(&self, a: &Value) -> String {
        a["path"].as_str().unwrap_or("").into()
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let out = out_path(ctx, &a, "docx")?;
        let (n, warns) = run_generator(DOCX_PY, "iam_docx.py", "python-docx", "docx", &a, &out).await?;
        Ok(generated_msg("Documento criado", &out, n, "blocos", &warns))
    }
}

// ======================= PDF =======================

fn svg_chart(spec: &Value, pal: &Palette) -> String {
    let labels: Vec<String> = spec["labels"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|x| x.as_str().map(String::from).unwrap_or(x.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let series: Vec<(String, Vec<f64>)> = if let Some(s) = spec["series"].as_array() {
        s.iter()
            .map(|x| {
                (
                    x["name"].as_str().unwrap_or("").to_string(),
                    x["values"]
                        .as_array()
                        .map(|v| v.iter().filter_map(|n| n.as_f64()).collect())
                        .unwrap_or_default(),
                )
            })
            .collect()
    } else {
        vec![(
            "".into(),
            spec["values"]
                .as_array()
                .map(|v| v.iter().filter_map(|n| n.as_f64()).collect())
                .unwrap_or_default(),
        )]
    };
    let title = spec["title"].as_str().unwrap_or("");
    let (w, h, pl, pb, pt) = (
        680.0,
        300.0,
        56.0,
        46.0,
        if title.is_empty() { 16.0 } else { 40.0 },
    );
    let mut s = format!(
        r#"<svg class="chart" viewBox="0 0 {w} {h}" xmlns="http://www.w3.org/2000/svg" font-family="inherit">"#
    );
    if !title.is_empty() {
        s.push_str(&format!(r#"<text x="{}" y="24" text-anchor="middle" font-size="15" font-weight="600" fill="{}">{}</text>"#, w / 2.0, hex(pal.dark), esc(title)));
    }
    let kind = spec["type"].as_str().unwrap_or("bar");
    if kind == "pie" || kind == "donut" {
        let vals = &series[0].1;
        let total: f64 = vals.iter().sum::<f64>().max(1e-9);
        let (cx, cy, r) = (200.0, (h + pt) / 2.0 - 4.0, (h - pt - 20.0) / 2.0);
        let mut a0 = -std::f64::consts::FRAC_PI_2;
        for (i, v) in vals.iter().enumerate() {
            let a1 = a0 + v / total * std::f64::consts::TAU;
            let (x0, y0, x1, y1) = (
                cx + r * a0.cos(),
                cy + r * a0.sin(),
                cx + r * a1.cos(),
                cy + r * a1.sin(),
            );
            let large = if a1 - a0 > std::f64::consts::PI { 1 } else { 0 };
            s.push_str(&format!(r##"<path d="M{cx},{cy} L{x0:.1},{y0:.1} A{r},{r} 0 {large} 1 {x1:.1},{y1:.1} Z" fill="{}" stroke="#fff" stroke-width="2"/>"##, hex(pal.series[i % 6])));
            let ly = pt + 10.0 + i as f64 * 22.0;
            s.push_str(&format!(r#"<rect x="400" y="{ly}" width="12" height="12" rx="2" fill="{}"/><text x="420" y="{}" font-size="12" fill="{}">{} — {:.1}%</text>"#, hex(pal.series[i % 6]), ly + 10.5, hex(pal.text), esc(labels.get(i).map(String::as_str).unwrap_or("")), v / total * 100.0));
            a0 = a1;
        }
        if kind == "donut" {
            s.push_str(&format!(
                r##"<circle cx="{cx}" cy="{cy}" r="{}" fill="#fff"/>"##,
                r * 0.55
            ));
        }
        s.push_str("</svg>");
        return s;
    }
    let max = series
        .iter()
        .flat_map(|x| x.1.iter())
        .cloned()
        .fold(0.0f64, f64::max)
        .max(1e-9);
    let n = labels.len().max(series[0].1.len()).max(1);
    let (cw, ch) = (w - pl - 16.0, h - pt - pb);
    // grade
    for i in 0..=4 {
        let y = pt + ch - ch * i as f64 / 4.0;
        s.push_str(&format!(
            r#"<line x1="{pl}" x2="{}" y1="{y:.1}" y2="{y:.1}" stroke="{}" stroke-width="1"/>"#,
            w - 16.0,
            hex(pal.border)
        ));
        s.push_str(&format!(
            r#"<text x="{}" y="{:.1}" text-anchor="end" font-size="10.5" fill="{}">{}</text>"#,
            pl - 8.0,
            y + 4.0,
            hex(pal.muted),
            short_num(max * i as f64 / 4.0)
        ));
    }
    let slot = cw / n as f64;
    for (i, l) in labels.iter().enumerate() {
        s.push_str(&format!(
            r#"<text x="{:.1}" y="{}" text-anchor="middle" font-size="10.5" fill="{}">{}</text>"#,
            pl + slot * (i as f64 + 0.5),
            h - pb + 18.0,
            hex(pal.muted),
            esc(l)
        ));
    }
    if kind == "line" {
        for (k, (_, vals)) in series.iter().enumerate() {
            let pts: Vec<String> = vals
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    format!(
                        "{:.1},{:.1}",
                        pl + slot * (i as f64 + 0.5),
                        pt + ch - ch * v / max
                    )
                })
                .collect();
            s.push_str(&format!(r#"<polyline points="{}" fill="none" stroke="{}" stroke-width="2.5" stroke-linejoin="round"/>"#, pts.join(" "), hex(pal.series[k % 6])));
            for p in &pts {
                let (x, y) = p.split_once(',').unwrap();
                s.push_str(&format!(
                    r#"<circle cx="{x}" cy="{y}" r="3.5" fill="{}"/>"#,
                    hex(pal.series[k % 6])
                ));
            }
        }
    } else {
        let ns = series.len() as f64;
        let bw = slot * 0.7 / ns;
        for (k, (_, vals)) in series.iter().enumerate() {
            for (i, v) in vals.iter().enumerate() {
                let bh = ch * v / max;
                let x = pl + slot * i as f64 + slot * 0.15 + bw * k as f64;
                s.push_str(&format!(r#"<rect x="{x:.1}" y="{:.1}" width="{bw:.1}" height="{bh:.1}" rx="3" fill="{}"/>"#, pt + ch - bh, hex(pal.series[k % 6])));
                if ns == 1.0 {
                    s.push_str(&format!(r#"<text x="{:.1}" y="{:.1}" text-anchor="middle" font-size="10" fill="{}">{}</text>"#, x + bw / 2.0, pt + ch - bh - 5.0, hex(pal.text), short_num(*v)));
                }
            }
        }
    }
    if series.len() > 1 {
        for (k, (name, _)) in series.iter().enumerate() {
            let x = pl + k as f64 * 130.0;
            s.push_str(&format!(r#"<rect x="{x}" y="{}" width="10" height="10" rx="2" fill="{}"/><text x="{}" y="{}" font-size="11" fill="{}">{}</text>"#, h - 14.0, hex(pal.series[k % 6]), x + 15.0, h - 5.0, hex(pal.text), esc(name)));
        }
    }
    s.push_str("</svg>");
    s
}

fn short_num(v: f64) -> String {
    let a = v.abs();
    if a >= 1e9 {
        format!("{:.1}B", v / 1e9)
    } else if a >= 1e6 {
        format!("{:.1}M", v / 1e6)
    } else if a >= 1e3 {
        format!("{:.1}k", v / 1e3)
    } else if v.fract() == 0.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.1}")
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn markdown_to_html(md: &str, pal: &Palette) -> String {
    use pulldown_cmark::{html, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES;
    let mut events = vec![];
    let mut in_chart = false;
    let mut chart_buf = String::new();
    for ev in Parser::new_ext(md, opts) {
        match &ev {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(lang)))
                if lang.as_ref() == "chart" =>
            {
                in_chart = true;
                chart_buf.clear();
            }
            Event::End(TagEnd::CodeBlock) if in_chart => {
                in_chart = false;
                let spec: Value = serde_json::from_str(&chart_buf).unwrap_or(json!({}));
                events.push(Event::Html(
                    format!("<figure>{}</figure>", svg_chart(&spec, pal)).into(),
                ));
            }
            Event::Text(t) if in_chart => chart_buf.push_str(t),
            _ if in_chart => {}
            _ => events.push(ev),
        }
    }
    let mut out = String::new();
    html::push_html(&mut out, events.into_iter());
    // callouts: > **Nota:** / **Atenção:** / **Dica:**
    let re = regex::Regex::new(r"<blockquote>\s*<p><strong>(Nota|Atenção|Atencao|Dica|Importante|Aviso|Note|Warning|Tip)[:：]?</strong>").unwrap();
    re.replace_all(&out, |c: &regex::Captures| {
        let k = match &c[1] {
            "Atenção" | "Atencao" | "Aviso" | "Warning" => "warn",
            "Dica" | "Tip" => "tip",
            _ => "note",
        };
        format!(
            "<blockquote class=\"callout {k}\"><p><strong>{}</strong>",
            &c[1]
        )
    })
    .to_string()
}

pub fn html_document(
    body: &str,
    title: &str,
    subtitle: &str,
    author: &str,
    pal: &Palette,
    cover: bool,
    landscape: bool,
) -> String {
    let date = chrono::Local::now().format("%d/%m/%Y");
    let cover_html = if cover {
        format!(
            r#"<section class="cover"><div class="band"></div><div class="ct"><div class="kicker">{}</div><h1>{}</h1><p class="sub">{}</p></div><div class="meta">{}<br>{date}</div></section>"#,
            esc(author),
            esc(title),
            esc(subtitle),
            esc(author)
        )
    } else {
        String::new()
    };
    format!(
        r#"<!DOCTYPE html><html lang="pt-BR"><head><meta charset="utf-8"><title>{t}</title><style>
@page {{ size: A4 {orient}; margin: 20mm 18mm 22mm 18mm;
  @bottom-right {{ content: counter(page) " / " counter(pages); font: 9pt 'Segoe UI', Inter, Arial, sans-serif; color: {muted}; }}
  @bottom-left {{ content: "{t}"; font: 9pt 'Segoe UI', Inter, Arial, sans-serif; color: {muted}; }} }}
@page :first {{ margin: {first_margin}; @bottom-right {{ content: none }} @bottom-left {{ content: none }} }}
* {{ box-sizing: border-box; }}
html {{ -webkit-print-color-adjust: exact; print-color-adjust: exact; }}
body {{ font-family: 'Segoe UI', Inter, 'Helvetica Neue', Arial, sans-serif; font-size: 10.5pt; line-height: 1.55; color: {text}; margin: 0; }}
h1, h2, h3, h4 {{ color: {primary}; line-height: 1.25; break-after: avoid; }}
h1 {{ font-size: 22pt; margin: 0 0 6pt; letter-spacing: -0.3px; }}
h2 {{ font-size: 15pt; margin: 20pt 0 8pt; padding-bottom: 4pt; border-bottom: 2px solid {accent}; }}
h3 {{ font-size: 12pt; margin: 14pt 0 6pt; color: {secondary}; }}
p {{ margin: 0 0 8pt; }} a {{ color: {secondary}; }}
ul, ol {{ margin: 0 0 8pt; padding-left: 18pt; }} li {{ margin: 2pt 0; }}
table {{ width: 100%; border-collapse: collapse; margin: 10pt 0 14pt; font-size: 9.5pt; break-inside: auto; }}
thead th {{ background: {primary}; color: #fff; text-align: left; padding: 6pt 8pt; font-weight: 600; }}
thead {{ display: table-header-group; }} tr {{ break-inside: avoid; }}
td {{ padding: 5pt 8pt; border-bottom: 1px solid {border}; }}
tbody tr:nth-child(even) td {{ background: {zebra}; }}
td:not(:first-child) {{ font-variant-numeric: tabular-nums; }}
code {{ font-family: 'Cascadia Code', Consolas, monospace; font-size: 9pt; background: {light}; padding: 1pt 4pt; border-radius: 3px; }}
pre {{ background: {dark}; color: #f2f2f2; padding: 10pt 12pt; border-radius: 6px; overflow: hidden; white-space: pre-wrap; break-inside: avoid; }}
pre code {{ background: none; color: inherit; padding: 0; }}
blockquote {{ margin: 10pt 0; padding: 8pt 12pt; border-left: 4px solid {secondary}; background: {light}; border-radius: 0 6px 6px 0; }}
blockquote.callout.warn {{ border-color: #D97706; background: #FFF7E6; }}
blockquote.callout.tip {{ border-color: {accent}; }}
blockquote p:last-child {{ margin: 0; }}
hr {{ border: 0; border-top: 1px solid {border}; margin: 16pt 0; }}
img {{ max-width: 100%; }} figure {{ margin: 12pt 0; break-inside: avoid; }} svg.chart {{ width: 100%; height: auto; }}
.cover {{ height: {cover_h}; position: relative; break-after: page; display: flex; flex-direction: column; justify-content: center; padding: 0 22mm; overflow: hidden; }}
.cover .band {{ position: absolute; top: 0; left: 0; right: 0; height: 38%; background: linear-gradient(135deg, {primary}, {secondary}); }}
.cover .band::after {{ content: ""; position: absolute; left: 22mm; bottom: -6px; width: 60mm; height: 12px; background: {accent}; border-radius: 6px; }}
.cover .ct {{ position: relative; margin-top: 40mm; }}
.cover .kicker {{ text-transform: uppercase; letter-spacing: 2px; font-size: 9pt; color: {accent}; font-weight: 700; }}
.cover h1 {{ font-size: 34pt; margin: 8pt 0; color: {dark}; }}
.cover .sub {{ font-size: 14pt; color: {muted}; max-width: 140mm; }}
.cover .meta {{ position: absolute; bottom: 22mm; left: 22mm; font-size: 10pt; color: {muted}; border-top: 3px solid {accent}; padding-top: 8pt; }}
.header-title {{ border-bottom: 3px solid {accent}; padding-bottom: 8pt; margin-bottom: 14pt; }}
.header-title .sub {{ color: {muted}; font-size: 11pt; }}
.kpis {{ display: flex; gap: 10pt; margin: 10pt 0 16pt; }}
.kpi {{ flex: 1; background: {light}; border-radius: 8px; padding: 10pt 12pt; border-top: 3px solid {primary}; }}
.kpi .v {{ font-size: 18pt; font-weight: 700; color: {primary}; }} .kpi .l {{ font-size: 9pt; color: {muted}; text-transform: uppercase; letter-spacing: .5px; }}
</style></head><body>{cover_html}{head}{body}</body></html>"#,
        t = esc(title),
        orient = if landscape { "landscape" } else { "portrait" },
        first_margin = if cover { "0" } else { "20mm 18mm 22mm 18mm" },
        cover_h = if landscape { "210mm" } else { "297mm" },
        primary = hex(pal.primary),
        secondary = hex(pal.secondary),
        accent = hex(pal.accent),
        dark = hex(pal.dark),
        light = hex(pal.light),
        zebra = hex(pal.zebra),
        border = hex(pal.border),
        text = hex(pal.text),
        muted = hex(pal.muted),
        head = if !cover && !title.is_empty() {
            format!(
                r#"<div class="header-title"><h1>{}</h1><div class="sub">{}</div></div>"#,
                esc(title),
                esc(subtitle)
            )
        } else {
            String::new()
        },
    )
}

pub fn find_chrome() -> Option<PathBuf> {
    let cands: Vec<String> = if cfg!(windows) {
        let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
        let pf86 =
            std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| r"C:\Program Files (x86)".into());
        let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
        vec![
            format!(r"{pf}\Google\Chrome\Application\chrome.exe"),
            format!(r"{pf86}\Google\Chrome\Application\chrome.exe"),
            format!(r"{local}\Google\Chrome\Application\chrome.exe"),
            format!(r"{pf86}\Microsoft\Edge\Application\msedge.exe"),
            format!(r"{pf}\Microsoft\Edge\Application\msedge.exe"),
        ]
    } else {
        [
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
            "microsoft-edge",
        ]
        .iter()
        .filter_map(|b| which::which(b).ok().map(|p| p.display().to_string()))
        .collect()
    };
    cands.into_iter().map(PathBuf::from).find(|p| p.exists())
}

pub async fn html_to_pdf(html: &str, out: &Path, chrome_cfg: &Option<String>) -> Result<()> {
    let chrome = chrome_cfg
        .clone()
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .or_else(find_chrome)
        .ok_or_else(|| {
            anyhow!("Chrome/Edge não encontrado para gerar o PDF (defina browser.chrome_path)")
        })?;
    let tmpdir = std::env::temp_dir().join(format!(
        "iam-pdf-{}",
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    ));
    std::fs::create_dir_all(&tmpdir)?;
    let html_path = tmpdir.join("doc.html");
    std::fs::write(&html_path, html)?;
    let url = format!(
        "file:///{}",
        html_path
            .display()
            .to_string()
            .replace('\\', "/")
            .trim_start_matches('/')
    );
    let mut cmd = tokio::process::Command::new(&chrome);
    cmd.args([
        "--headless=new",
        "--disable-gpu",
        "--no-pdf-header-footer",
        "--no-first-run",
        "--hide-scrollbars",
    ])
    .arg(format!(
        "--user-data-dir={}",
        tmpdir.join("profile").display()
    ))
    .arg(format!("--print-to-pdf={}", out.display()))
    .arg("--virtual-time-budget=3000");
    #[cfg(unix)]
    {
        // Chrome exige --no-sandbox quando roda como root (containers)
        if crate::tools::browser::is_root() {
            cmd.arg("--no-sandbox");
        }
    }
    cmd.arg(&url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    let o = tokio::time::timeout(std::time::Duration::from_secs(120), cmd.output())
        .await
        .map_err(|_| anyhow!("Chrome não terminou em 120s"))??;
    let _ = std::fs::remove_dir_all(&tmpdir);
    if !out.exists() {
        bail!(
            "falha ao gerar PDF: {}",
            String::from_utf8_lossy(&o.stderr)
                .lines()
                .last()
                .unwrap_or("")
        );
    }
    Ok(())
}

pub struct CreatePdf;

#[async_trait]
impl Tool for CreatePdf {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "create_pdf".into(),
            description: "Cria um PDF com design a partir de Markdown (ou HTML completo): capa opcional, títulos na cor da paleta, tabelas com cabeçalho colorido e zebra, \
                callouts (> **Nota:** / **Atenção:** / **Dica:**), blocos de código, numeração de páginas e gráficos via bloco ```chart {\"type\":\"bar|line|pie|donut\",\"title\":...,\"labels\":[...],\"values\":[...]} ``` \
                (ou \"series\":[{\"name\",\"values\"}]). Cartões de KPI: <div class=\"kpis\"><div class=\"kpi\"><div class=\"v\">R$ 1,2M</div><div class=\"l\">Receita</div></div></div>. \
                Paletas: oceano, esmeralda, grafite, corporativo, terra, violeta, mono. Leia a skill pdf-design antes de documentos importantes."
                .into(),
            parameters: json!({"type":"object","properties":{
                "path":{"type":"string"},
                "markdown":{"type":"string"},
                "html":{"type":"string","description":"HTML completo (substitui o template)"},
                "title":{"type":"string"},"subtitle":{"type":"string"},"author":{"type":"string"},
                "palette":{"type":"string"},"cover":{"type":"boolean"},"landscape":{"type":"boolean"},
                "save_html":{"type":"boolean","description":"Também salva o .html ao lado"}
            },"required":["path"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Write
    }
    fn subject(&self, a: &Value) -> String {
        a["path"].as_str().unwrap_or("").into()
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let out = out_path(ctx, &a, "pdf")?;
        let pal = palette(a["palette"].as_str());
        let html = match a["html"].as_str() {
            Some(h) if !h.trim().is_empty() => h.to_string(),
            _ => {
                let md = a["markdown"]
                    .as_str()
                    .ok_or_else(|| anyhow!("informe markdown ou html"))?;
                html_document(
                    &markdown_to_html(md, &pal),
                    a["title"].as_str().unwrap_or(""),
                    a["subtitle"].as_str().unwrap_or(""),
                    a["author"].as_str().unwrap_or(""),
                    &pal,
                    a["cover"].as_bool().unwrap_or(false),
                    a["landscape"].as_bool().unwrap_or(false),
                )
            }
        };
        if a["save_html"].as_bool().unwrap_or(false) {
            std::fs::write(out.with_extension("html"), &html)?;
        }
        html_to_pdf(&html, &out, &ctx.cfg.browser.chrome_path).await?;
        Ok(format!(
            "PDF criado: {} ({} KB)",
            out.display(),
            std::fs::metadata(&out).map(|m| m.len() / 1024).unwrap_or(0)
        ))
    }
}

/// Lê .xlsx/.xls/.ods como texto tabular (usado por read_file).
pub fn read_spreadsheet(p: &Path, max_rows: usize) -> Result<String> {
    use calamine::{open_workbook_auto, Data, Reader};
    let mut wb = open_workbook_auto(p)?;
    let mut out = String::new();
    for name in wb.sheet_names().to_owned() {
        let Ok(range) = wb.worksheet_range(&name) else {
            continue;
        };
        let (h, w) = range.get_size();
        out.push_str(&format!(
            "## Planilha \"{name}\" ({h} linhas × {w} colunas)\n"
        ));
        for row in range.rows().take(max_rows) {
            let cells: Vec<String> = row
                .iter()
                .map(|c| match c {
                    Data::Empty => String::new(),
                    Data::DateTime(d) => d
                        .as_datetime()
                        .map(|x| {
                            if x.time() == chrono::NaiveTime::MIN {
                                x.format("%d/%m/%Y").to_string()
                            } else {
                                x.format("%d/%m/%Y %H:%M").to_string()
                            }
                        })
                        .unwrap_or_else(|| d.to_string()),
                    Data::Float(f) => {
                        if f.fract() == 0.0 {
                            format!("{f:.0}")
                        } else {
                            f.to_string()
                        }
                    }
                    other => other.to_string(),
                })
                .collect();
            out.push_str(&cells.join(" | "));
            out.push('\n');
        }
        if h > max_rows {
            out.push_str(&format!("… +{} linhas\n", h - max_rows));
        }
        out.push('\n');
    }
    Ok(out)
}
