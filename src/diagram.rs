//! Diagramas visuais sem dependências externas: ER de banco de dados, grafos de nós, fluxogramas e arquitetura.
//! Layout em camadas (estilo Sugiyama simplificado), cores por paleta/nó/grupo ou monocromático.
//! Saídas: .svg, .html, .png, .pdf (via Chrome/Edge headless) e .mmd (Mermaid).

use crate::docs::{palette, Palette};
use crate::tools::{arg_str, Category, Tool, ToolCtx};
use crate::types::ToolSpec;
use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
fn hex(c: u32) -> String {
    format!("#{c:06X}")
}
fn parse_color(s: &str) -> Option<String> {
    let s = s.trim();
    if s.starts_with('#') || s.starts_with("rgb") || s.chars().all(|c| c.is_ascii_alphabetic()) {
        Some(s.to_string())
    } else {
        None
    }
}

struct Node {
    id: String,
    lines: Vec<(String, String, String)>, // (texto, tipo, marcador) — tabelas têm várias linhas
    title: String,
    shape: String,
    color: Option<String>,
    group: Option<String>,
    w: f64,
    h: f64,
    x: f64,
    y: f64,
    rank: usize,
}

struct Edge {
    from: String,
    to: String,
    label: String,
    dashed: bool,
    from_row: Option<usize>,
    to_row: Option<usize>,
    many_to_one: bool,
}

const ROW_H: f64 = 22.0;
const HEAD_H: f64 = 30.0;
const CHAR_W: f64 = 7.2;

fn text_w(s: &str) -> f64 {
    s.chars().count() as f64 * CHAR_W
}

/// Constrói nós e arestas a partir da especificação.
fn build(spec: &Value) -> Result<(Vec<Node>, Vec<Edge>, bool)> {
    let mut nodes = vec![];
    let mut edges = vec![];
    let is_er = spec["type"].as_str() == Some("er") || spec.get("tables").is_some();
    if is_er {
        for t in spec["tables"].as_array().cloned().unwrap_or_default() {
            let name = t["name"].as_str().unwrap_or("tabela").to_string();
            let mut lines = vec![];
            for c in t["columns"].as_array().cloned().unwrap_or_default() {
                let cname = c["name"].as_str().unwrap_or("").to_string();
                let ty = c["type"].as_str().unwrap_or("").to_string();
                let mark = if c["pk"].as_bool().unwrap_or(false) {
                    "PK"
                } else if c.get("fk").map(|f| !f.is_null()).unwrap_or(false) {
                    "FK"
                } else if c["unique"].as_bool().unwrap_or(false) {
                    "UQ"
                } else {
                    ""
                };
                lines.push((cname, ty, mark.to_string()));
            }
            let w = lines
                .iter()
                .map(|(n, t, _)| text_w(n) + text_w(t) + 70.0)
                .fold(text_w(&name) + 40.0, f64::max)
                .max(180.0);
            let h = HEAD_H + lines.len().max(1) as f64 * ROW_H + 6.0;
            nodes.push(Node {
                id: name.clone(),
                title: name,
                lines,
                shape: "table".into(),
                color: t["color"].as_str().and_then(parse_color),
                group: t["group"].as_str().map(String::from),
                w,
                h,
                x: 0.0,
                y: 0.0,
                rank: 0,
            });
        }
        // relações a partir de colunas fk "tabela.coluna"
        for t in spec["tables"].as_array().cloned().unwrap_or_default() {
            let name = t["name"].as_str().unwrap_or("").to_string();
            for (i, c) in t["columns"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .enumerate()
            {
                if let Some(fk) = c["fk"].as_str() {
                    let (tt, tc) = fk.split_once('.').unwrap_or((fk, "id"));
                    let to_row = nodes
                        .iter()
                        .find(|n| n.id == tt)
                        .and_then(|n| n.lines.iter().position(|l| l.0 == tc));
                    edges.push(Edge {
                        from: name.clone(),
                        to: tt.to_string(),
                        label: String::new(),
                        dashed: false,
                        from_row: Some(i),
                        to_row,
                        many_to_one: true,
                    });
                }
            }
        }
        for r in spec["relations"].as_array().cloned().unwrap_or_default() {
            edges.push(Edge {
                from: r["from"].as_str().unwrap_or("").into(),
                to: r["to"].as_str().unwrap_or("").into(),
                label: r["label"].as_str().unwrap_or("").into(),
                dashed: r["style"].as_str() == Some("dashed"),
                from_row: None,
                to_row: None,
                many_to_one: true,
            });
        }
    } else {
        for n in spec["nodes"].as_array().cloned().unwrap_or_default() {
            let (id, label) = match &n {
                Value::String(s) => (s.clone(), s.clone()),
                _ => {
                    let id = n["id"].as_str().unwrap_or("").to_string();
                    (
                        id.clone(),
                        n["label"].as_str().map(String::from).unwrap_or(id),
                    )
                }
            };
            let shape = n["shape"].as_str().unwrap_or("round").to_string();
            let lines: Vec<String> = label.split('\n').map(String::from).collect();
            let w = lines.iter().map(|l| text_w(l)).fold(0.0, f64::max) + 36.0;
            let (w, h) = match shape.as_str() {
                "diamond" => (
                    (w * 1.5).max(120.0),
                    (lines.len() as f64 * 18.0 + 50.0).max(70.0),
                ),
                "circle" => {
                    let d = w.max(lines.len() as f64 * 18.0 + 30.0).max(70.0);
                    (d, d)
                }
                _ => (w.max(110.0), lines.len() as f64 * 18.0 + 24.0),
            };
            nodes.push(Node {
                id,
                title: label,
                lines: vec![],
                shape,
                color: n["color"].as_str().and_then(parse_color),
                group: n["group"].as_str().map(String::from),
                w,
                h,
                x: 0.0,
                y: 0.0,
                rank: 0,
            });
        }
        for e in spec["edges"].as_array().cloned().unwrap_or_default() {
            let (from, to, label) = match &e {
                Value::Array(a) => (
                    a.first().and_then(|x| x.as_str()).unwrap_or("").into(),
                    a.get(1).and_then(|x| x.as_str()).unwrap_or("").into(),
                    a.get(2).and_then(|x| x.as_str()).unwrap_or("").into(),
                ),
                _ => (
                    e["from"].as_str().unwrap_or("").into(),
                    e["to"].as_str().unwrap_or("").into(),
                    e["label"].as_str().unwrap_or("").into(),
                ),
            };
            edges.push(Edge {
                from,
                to,
                label,
                dashed: e["style"].as_str() == Some("dashed"),
                from_row: None,
                to_row: None,
                many_to_one: false,
            });
        }
        // nós citados só nas arestas
        let known: Vec<String> = nodes.iter().map(|n| n.id.clone()).collect();
        let mut extra = vec![];
        for e in &edges {
            for id in [&e.from, &e.to] {
                if !known.contains(id) && !extra.contains(id) {
                    extra.push(id.clone());
                }
            }
        }
        for id in extra {
            nodes.push(Node {
                w: text_w(&id).max(74.0) + 36.0,
                h: 42.0,
                title: id.clone(),
                id,
                lines: vec![],
                shape: "round".into(),
                color: None,
                group: None,
                x: 0.0,
                y: 0.0,
                rank: 0,
            });
        }
    }
    if nodes.is_empty() {
        bail!("diagrama vazio: informe tables (ER) ou nodes/edges");
    }
    Ok((nodes, edges, is_er))
}

/// Layout em camadas: rank pelo caminho mais longo, ordem por baricentro.
fn layout(nodes: &mut [Node], edges: &[Edge], horizontal: bool, gap_main: f64, gap_cross: f64) {
    let idx: HashMap<String, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.clone(), i))
        .collect();
    let n = nodes.len();
    // ER: tabela referenciada fica antes (pai → filho)
    let pairs: Vec<(usize, usize)> = edges
        .iter()
        .filter_map(|e| Some((*idx.get(&e.from)?, *idx.get(&e.to)?)))
        .filter(|(a, b)| a != b)
        .collect();
    let mut rank = vec![0usize; n];
    for _ in 0..n {
        let mut changed = false;
        for &(a, b) in &pairs {
            // arestas de ER apontam filho→pai; ranqueia pai primeiro
            let (src, dst) = if nodes[a].shape == "table" {
                (b, a)
            } else {
                (a, b)
            };
            if rank[dst] < rank[src] + 1 && rank[src] + 1 < n {
                rank[dst] = rank[src] + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    for (i, r) in rank.iter().enumerate() {
        nodes[i].rank = *r;
    }
    let max_rank = rank.iter().copied().max().unwrap_or(0);
    let mut layers: Vec<Vec<usize>> = vec![vec![]; max_rank + 1];
    for i in 0..n {
        layers[rank[i]].push(i);
    }
    // camadas muito largas (ex.: ER sem relações) quebram em linhas
    let max_per_layer = ((n as f64).sqrt().ceil() as usize).max(3);
    let mut wrapped: Vec<Vec<usize>> = vec![];
    for l in layers {
        for chunk in l.chunks(max_per_layer.max(if horizontal { 6 } else { 4 })) {
            wrapped.push(chunk.to_vec());
        }
    }
    let mut layers = wrapped;
    // baricentro (2 passadas)
    let mut pos = vec![0.0f64; n];
    for _ in 0..2 {
        for l in layers.iter_mut() {
            for (k, &i) in l.iter().enumerate() {
                pos[i] = k as f64;
            }
        }
        for li in 1..layers.len() {
            let mut keyed: Vec<(f64, usize)> = layers[li]
                .iter()
                .map(|&i| {
                    let nb: Vec<f64> = pairs
                        .iter()
                        .filter_map(|&(a, b)| {
                            if a == i {
                                Some(pos[b])
                            } else if b == i {
                                Some(pos[a])
                            } else {
                                None
                            }
                        })
                        .collect();
                    (
                        if nb.is_empty() {
                            pos[i]
                        } else {
                            nb.iter().sum::<f64>() / nb.len() as f64
                        },
                        i,
                    )
                })
                .collect();
            keyed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            layers[li] = keyed.into_iter().map(|x| x.1).collect();
        }
    }
    // coordenadas
    let mut main = 40.0;
    let cross_sizes: Vec<f64> = layers
        .iter()
        .map(|l| {
            l.iter()
                .map(|&i| if horizontal { nodes[i].h } else { nodes[i].w })
                .sum::<f64>()
                + gap_cross * (l.len().saturating_sub(1)) as f64
        })
        .collect();
    let max_cross = cross_sizes.iter().cloned().fold(0.0, f64::max);
    for (li, l) in layers.iter().enumerate() {
        let thick = l
            .iter()
            .map(|&i| if horizontal { nodes[i].w } else { nodes[i].h })
            .fold(0.0, f64::max);
        let mut c = 40.0 + (max_cross - cross_sizes[li]) / 2.0;
        for &i in l {
            if horizontal {
                nodes[i].x = main;
                nodes[i].y = c;
                c += nodes[i].h + gap_cross;
            } else {
                nodes[i].x = c;
                nodes[i].y = main;
                c += nodes[i].w + gap_cross;
            }
        }
        main += thick + gap_main;
    }
}

pub fn render_svg(spec: &Value) -> Result<String> {
    let (mut nodes, edges, is_er) = build(spec)?;
    let colored = spec["colored"].as_bool().unwrap_or(true);
    let pal: Palette = if colored {
        palette(spec["palette"].as_str())
    } else {
        palette(Some("mono"))
    };
    let horizontal = matches!(spec["direction"].as_str(), Some("LR") | Some("RL"))
        || (is_er && spec["direction"].is_null());
    layout(
        &mut nodes,
        &edges,
        horizontal,
        if is_er { 110.0 } else { 70.0 },
        if is_er { 40.0 } else { 34.0 },
    );
    // cores por grupo
    let mut group_colors: BTreeMap<String, String> = BTreeMap::new();
    for g in spec["groups"].as_array().cloned().unwrap_or_default() {
        if let (Some(id), Some(c)) = (g["id"].as_str(), g["color"].as_str()) {
            group_colors.insert(id.into(), c.into());
        }
    }
    let mut gi = 0;
    for n in &nodes {
        if let Some(g) = &n.group {
            if !group_colors.contains_key(g) {
                // começa da 2ª cor para os grupos não se confundirem com os nós sem grupo
                group_colors.insert(g.clone(), hex(pal.series[(gi + 1) % 6]));
                gi += 1;
            }
        }
    }
    let fill_of = |n: &Node| -> String {
        if !colored {
            return "#333333".into();
        }
        n.color
            .clone()
            .or_else(|| n.group.as_ref().and_then(|g| group_colors.get(g).cloned()))
            .unwrap_or_else(|| hex(pal.primary))
    };
    let pos: HashMap<String, (f64, f64, f64, f64)> = nodes
        .iter()
        .map(|n| (n.id.clone(), (n.x, n.y, n.w, n.h)))
        .collect();
    let rank_of: HashMap<String, usize> = nodes.iter().map(|n| (n.id.clone(), n.rank)).collect();
    let max_right = nodes.iter().map(|n| n.x + n.w).fold(0.0, f64::max);
    let max_bottom = nodes.iter().map(|n| n.y + n.h).fold(0.0, f64::max);
    let mut side_offset = 0.0;
    let title = spec["title"].as_str().unwrap_or("");
    let top = if title.is_empty() { 0.0 } else { 40.0 };
    let skips = if is_er { 0.0 } else { edges.len() as f64 };
    let width = nodes.iter().map(|n| n.x + n.w).fold(0.0, f64::max)
        + if horizontal {
            40.0
        } else {
            120.0 + skips.min(4.0) * 26.0
        };
    let height = nodes.iter().map(|n| n.y + n.h).fold(0.0, f64::max)
        + top
        + if horizontal && !is_er {
            80.0 + skips.min(4.0) * 26.0
        } else {
            40.0
        };
    let bg = spec["background"].as_str().unwrap_or("#FFFFFF");
    let font = "Segoe UI, Inter, Helvetica, Arial, sans-serif";
    let mut s = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width:.0} {height:.0}" width="{width:.0}" height="{height:.0}" font-family="{font}">
<defs>
<marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path d="M0,0 L10,5 L0,10 z" fill="{edge}"/></marker>
<filter id="sh" x="-10%" y="-10%" width="120%" height="130%"><feDropShadow dx="0" dy="1.5" stdDeviation="2" flood-color="#000" flood-opacity="0.12"/></filter>
</defs>
<rect width="100%" height="100%" fill="{bg}"/>"##,
        edge = if colored {
            hex(pal.muted)
        } else {
            "#555555".into()
        }
    );
    if !title.is_empty() {
        s.push_str(&format!(
            r#"<text x="40" y="30" font-size="18" font-weight="700" fill="{}">{}</text>"#,
            hex(pal.dark),
            esc(title)
        ));
    }
    s.push_str(&format!(r#"<g transform="translate(0,{top})">"#));
    // grupos (caixas de fundo)
    for (g, color) in &group_colors {
        let members: Vec<&Node> = nodes
            .iter()
            .filter(|n| n.group.as_deref() == Some(g))
            .collect();
        if members.is_empty() {
            continue;
        }
        let x0 = members.iter().map(|n| n.x).fold(f64::MAX, f64::min) - 16.0;
        let y0 = members.iter().map(|n| n.y).fold(f64::MAX, f64::min) - 28.0;
        let x1 = members.iter().map(|n| n.x + n.w).fold(0.0, f64::max) + 16.0;
        let y1 = members.iter().map(|n| n.y + n.h).fold(0.0, f64::max) + 16.0;
        let label = spec["groups"]
            .as_array()
            .and_then(|a| a.iter().find(|x| x["id"].as_str() == Some(g)))
            .and_then(|x| x["label"].as_str())
            .unwrap_or(g);
        let c = if colored {
            color.clone()
        } else {
            "#999999".into()
        };
        s.push_str(&format!(
            r#"<rect x="{x0:.1}" y="{y0:.1}" width="{:.1}" height="{:.1}" rx="12" fill="{c}" fill-opacity="0.07" stroke="{c}" stroke-opacity="0.45" stroke-dasharray="6 4"/><text x="{:.1}" y="{:.1}" font-size="12" font-weight="600" fill="{c}">{}</text>"#,
            x1 - x0,
            y1 - y0,
            x0 + 10.0,
            y0 + 17.0,
            esc(label)
        ));
    }
    // arestas
    let edge_color = if colored {
        hex(pal.muted)
    } else {
        "#555555".into()
    };
    for e in &edges {
        let (Some(a), Some(b)) = (pos.get(&e.from), pos.get(&e.to)) else {
            continue;
        };
        let (ax, ay, aw, ah) = *a;
        let (bx, by, bw, bh) = *b;
        let (x1, y1, x2, y2, c1x, c1y, c2x, c2y);
        if is_er {
            let ry = |y: f64, h: f64, row: Option<usize>| {
                row.map(|r| y + HEAD_H + r as f64 * ROW_H + ROW_H / 2.0 + 3.0)
                    .unwrap_or(y + h / 2.0)
            };
            let fy = ry(ay, ah, e.from_row);
            let ty = ry(by, bh, e.to_row);
            let left_to_right = ax + aw / 2.0 < bx + bw / 2.0;
            if left_to_right {
                x1 = ax + aw;
                x2 = bx;
            } else {
                x1 = ax;
                x2 = bx + bw;
            }
            y1 = fy;
            y2 = ty;
            let d = ((x2 - x1).abs() / 2.0).max(40.0);
            let sgn = if left_to_right { 1.0 } else { -1.0 };
            c1x = x1 + d * sgn;
            c1y = y1;
            c2x = x2 - d * sgn;
            c2y = y2;
            s.push_str(&format!(r#"<path d="M{x1:.1},{y1:.1} C{c1x:.1},{c1y:.1} {c2x:.1},{c2y:.1} {x2:.1},{y2:.1}" fill="none" stroke="{edge_color}" stroke-width="1.6"/>"#));
            // pé de galinha (muitos) no lado FK, barra dupla (um) no lado PK
            if e.many_to_one {
                let k = 12.0 * sgn;
                s.push_str(&format!(r#"<path d="M{:.1},{:.1} L{x1:.1},{:.1} M{:.1},{y1:.1} L{x1:.1},{y1:.1} M{:.1},{:.1} L{x1:.1},{:.1}" stroke="{edge_color}" stroke-width="1.6" fill="none"/>"#, x1 + k, y1, y1 - 6.0, x1 + k, x1 + k, y1, y1 + 6.0));
                let k2 = -10.0 * sgn;
                s.push_str(&format!(r#"<path d="M{:.1},{:.1} L{:.1},{:.1} M{:.1},{:.1} L{:.1},{:.1}" stroke="{edge_color}" stroke-width="1.6"/>"#, x2 + k2, y2 - 6.0, x2 + k2, y2 + 6.0, x2 + k2 * 1.5, y2 - 6.0, x2 + k2 * 1.5, y2 + 6.0));
            }
        } else if rank_of
            .get(&e.from)
            .zip(rank_of.get(&e.to))
            .map(|(a, b)| (*b as i64 - *a as i64).abs() > 1)
            .unwrap_or(false)
            && (if horizontal {
                (ay - by).abs() < 40.0
            } else {
                (ax + aw / 2.0 - bx - bw / 2.0).abs() < 40.0
            })
        {
            // aresta que pula camadas: contorna pela lateral para não passar por cima dos nós do meio
            side_offset += 26.0;
            if horizontal {
                x1 = ax + aw / 2.0;
                y1 = ay + ah;
                x2 = bx + bw / 2.0;
                y2 = by + bh;
                c1x = x1;
                c2x = x2;
                c1y = max_bottom + 30.0 + side_offset;
                c2y = c1y;
            } else {
                x1 = ax + aw;
                y1 = ay + ah / 2.0;
                x2 = bx + bw;
                y2 = by + bh / 2.0;
                c1x =
                    (ax + aw).max(bx + bw).max(max_right.min(ax + aw + 140.0)) + 40.0 + side_offset;
                c2x = c1x;
                c1y = y1;
                c2y = y2;
            }
            s.push_str(&format!(
                r#"<path d="M{x1:.1},{y1:.1} C{c1x:.1},{c1y:.1} {c2x:.1},{c2y:.1} {x2:.1},{y2:.1}" fill="none" stroke="{edge_color}" stroke-width="1.6" {} marker-end="url(#arrow)"/>"#,
                if e.dashed { r#"stroke-dasharray="6 4""# } else { "" }
            ));
        } else {
            if horizontal {
                if bx >= ax + aw {
                    x1 = ax + aw;
                    y1 = ay + ah / 2.0;
                    x2 = bx;
                    y2 = by + bh / 2.0;
                } else {
                    x1 = ax + aw / 2.0;
                    y1 = ay + ah;
                    x2 = bx + bw / 2.0;
                    y2 = by;
                }
                let d = ((x2 - x1).abs() / 2.0).max(30.0);
                c1x = x1 + d;
                c1y = y1;
                c2x = x2 - d;
                c2y = y2;
            } else {
                if by >= ay + ah {
                    x1 = ax + aw / 2.0;
                    y1 = ay + ah;
                    x2 = bx + bw / 2.0;
                    y2 = by;
                } else {
                    // aresta de volta (ciclo) sai pela lateral
                    x1 = ax + aw;
                    y1 = ay + ah / 2.0;
                    x2 = bx + bw;
                    y2 = by + bh / 2.0;
                }
                let d = ((y2 - y1).abs() / 2.0).max(30.0);
                if y2 > y1 {
                    c1x = x1;
                    c1y = y1 + d;
                    c2x = x2;
                    c2y = y2 - d;
                } else {
                    c1x = x1 + 60.0;
                    c1y = y1;
                    c2x = x2 + 60.0;
                    c2y = y2;
                }
            }
            s.push_str(&format!(
                r#"<path d="M{x1:.1},{y1:.1} C{c1x:.1},{c1y:.1} {c2x:.1},{c2y:.1} {x2:.1},{y2:.1}" fill="none" stroke="{edge_color}" stroke-width="1.6" {} marker-end="url(#arrow)"/>"#,
                if e.dashed { r#"stroke-dasharray="6 4""# } else { "" }
            ));
        }
        if !e.label.is_empty() {
            let (mx, my) = (
                0.125 * x1 + 0.375 * c1x + 0.375 * c2x + 0.125 * x2,
                0.125 * y1 + 0.375 * c1y + 0.375 * c2y + 0.125 * y2,
            );
            let w = text_w(&e.label) + 12.0;
            s.push_str(&format!(
                r#"<rect x="{:.1}" y="{:.1}" width="{w:.1}" height="18" rx="9" fill="{bg}" stroke="{edge_color}" stroke-opacity="0.4"/><text x="{mx:.1}" y="{:.1}" text-anchor="middle" font-size="11" fill="{}">{}</text>"#,
                mx - w / 2.0,
                my - 9.0,
                my + 4.0,
                hex(pal.text),
                esc(&e.label)
            ));
        }
    }
    // nós
    for n in &nodes {
        let fill = fill_of(n);
        let (x, y, w, h) = (n.x, n.y, n.w, n.h);
        if n.shape == "table" {
            s.push_str(&format!(r#"<g filter="url(#sh)"><rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" rx="8" fill="{bg}" stroke="{fill}" stroke-width="1.4"/>"#));
            s.push_str(&format!(r#"<path d="M{x:.1},{:.1} a8,8 0 0 1 8,-8 h{:.1} a8,8 0 0 1 8,8 v{:.1} h{:.1} z" fill="{fill}"/>"#, y + 8.0, w - 16.0, HEAD_H - 8.0, -w));
            s.push_str(&format!(r#"<text x="{:.1}" y="{:.1}" font-size="13" font-weight="700" fill="{}">{}</text></g>"#, x + 12.0, y + 20.0, if colored { "#FFFFFF" } else { "#FFFFFF" }, esc(&n.title)));
            for (i, (cname, ty, mark)) in n.lines.iter().enumerate() {
                let ry = y + HEAD_H + i as f64 * ROW_H;
                if i % 2 == 1 {
                    s.push_str(&format!(
                        r#"<rect x="{:.1}" y="{ry:.1}" width="{:.1}" height="{ROW_H}" fill="{}"/>"#,
                        x + 1.0,
                        w - 2.0,
                        if colored {
                            hex(pal.zebra)
                        } else {
                            "#F5F5F5".into()
                        }
                    ));
                }
                let (mcolor, bold) = match mark.as_str() {
                    "PK" => (
                        if colored {
                            hex(pal.accent)
                        } else {
                            "#000000".into()
                        },
                        "700",
                    ),
                    "FK" => (
                        if colored {
                            hex(pal.secondary)
                        } else {
                            "#444444".into()
                        },
                        "600",
                    ),
                    _ => (hex(pal.muted), "400"),
                };
                if !mark.is_empty() {
                    s.push_str(&format!(r#"<text x="{:.1}" y="{:.1}" font-size="9.5" font-weight="700" fill="{mcolor}">{mark}</text>"#, x + 10.0, ry + 15.5));
                }
                s.push_str(&format!(r#"<text x="{:.1}" y="{:.1}" font-size="12" font-weight="{bold}" fill="{}">{}</text>"#, x + 34.0, ry + 15.5, hex(pal.text), esc(cname)));
                s.push_str(&format!(r#"<text x="{:.1}" y="{:.1}" font-size="11" text-anchor="end" fill="{}">{}</text>"#, x + w - 10.0, ry + 15.5, hex(pal.muted), esc(ty)));
            }
            continue;
        }
        let text_color = if colored { "#FFFFFF" } else { "#111111" };
        let (nf, stroke) = if colored {
            (fill.clone(), fill.clone())
        } else {
            ("#FFFFFF".to_string(), "#333333".to_string())
        };
        let shape = match n.shape.as_str() {
            "rect" | "box" => format!(
                r#"<rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" rx="2" fill="{nf}" stroke="{stroke}" stroke-width="1.5"/>"#
            ),
            "circle" => format!(
                r#"<circle cx="{:.1}" cy="{:.1}" r="{:.1}" fill="{nf}" stroke="{stroke}" stroke-width="1.5"/>"#,
                x + w / 2.0,
                y + h / 2.0,
                w / 2.0
            ),
            "diamond" => format!(
                r#"<polygon points="{:.1},{y:.1} {:.1},{:.1} {:.1},{:.1} {x:.1},{:.1}" fill="{nf}" stroke="{stroke}" stroke-width="1.5"/>"#,
                x + w / 2.0,
                x + w,
                y + h / 2.0,
                x + w / 2.0,
                y + h,
                y + h / 2.0
            ),
            "db" | "database" | "cylinder" => format!(
                r#"<path d="M{x:.1},{:.1} a{:.1},8 0 0 0 {w:.1},0 v{:.1} a{:.1},8 0 0 1 -{w:.1},0 z" fill="{nf}" stroke="{stroke}" stroke-width="1.5"/><ellipse cx="{:.1}" cy="{:.1}" rx="{:.1}" ry="8" fill="{nf}" stroke="{stroke}" stroke-width="1.5" filter="brightness(1.2)"/>"#,
                y + 8.0,
                w / 2.0,
                h - 16.0,
                w / 2.0,
                x + w / 2.0,
                y + 8.0,
                w / 2.0
            ),
            "pill" | "terminal" => format!(
                r#"<rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" rx="{:.1}" fill="{nf}" stroke="{stroke}" stroke-width="1.5"/>"#,
                h / 2.0
            ),
            "note" => format!(
                r#"<rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" rx="2" fill="{}" stroke="{}" stroke-width="1"/>"#,
                if colored { "#FFF8DC" } else { "#FFFFFF" },
                "#C9B458"
            ),
            _ => format!(
                r#"<rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" rx="10" fill="{nf}" stroke="{stroke}" stroke-width="1.5"/>"#
            ),
        };
        s.push_str(&format!(r#"<g filter="url(#sh)">{shape}</g>"#));
        let lines: Vec<&str> = n.title.split('\n').collect();
        let tc = if n.shape == "note" {
            "#333333"
        } else {
            text_color
        };
        for (i, l) in lines.iter().enumerate() {
            let ty = y + h / 2.0 + (i as f64 - (lines.len() as f64 - 1.0) / 2.0) * 18.0 + 4.5;
            s.push_str(&format!(r#"<text x="{:.1}" y="{ty:.1}" text-anchor="middle" font-size="13" font-weight="{}" fill="{tc}">{}</text>"#, x + w / 2.0, if i == 0 { 600 } else { 400 }, esc(l)));
        }
    }
    s.push_str("</g></svg>");
    Ok(s)
}

/// Gera Mermaid equivalente (para abrir em outros editores).
pub fn to_mermaid(spec: &Value) -> String {
    if spec.get("tables").is_some() {
        let mut s = String::from("erDiagram\n");
        for t in spec["tables"].as_array().cloned().unwrap_or_default() {
            let name = t["name"].as_str().unwrap_or("");
            s.push_str(&format!("  {name} {{\n"));
            for c in t["columns"].as_array().cloned().unwrap_or_default() {
                let ty = c["type"]
                    .as_str()
                    .unwrap_or("string")
                    .split(['(', ' '])
                    .next()
                    .unwrap_or("string")
                    .to_string();
                let key = if c["pk"].as_bool().unwrap_or(false) {
                    " PK"
                } else if c.get("fk").map(|f| !f.is_null()).unwrap_or(false) {
                    " FK"
                } else {
                    ""
                };
                s.push_str(&format!(
                    "    {} {}{}\n",
                    if ty.is_empty() { "string" } else { &ty },
                    c["name"].as_str().unwrap_or(""),
                    key
                ));
            }
            s.push_str("  }\n");
        }
        for t in spec["tables"].as_array().cloned().unwrap_or_default() {
            for c in t["columns"].as_array().cloned().unwrap_or_default() {
                if let Some(fk) = c["fk"].as_str() {
                    let tt = fk.split('.').next().unwrap_or(fk);
                    s.push_str(&format!(
                        "  {tt} ||--o{{ {} : \"{}\"\n",
                        t["name"].as_str().unwrap_or(""),
                        c["name"].as_str().unwrap_or("")
                    ));
                }
            }
        }
        return s;
    }
    let dir = spec["direction"].as_str().unwrap_or("TB");
    let mut s = format!("flowchart {dir}\n");
    let id = |x: &str| crate::mcp::sanitize(x);
    for n in spec["nodes"].as_array().cloned().unwrap_or_default() {
        let (i, l, sh) = match &n {
            Value::String(x) => (x.clone(), x.clone(), "round".to_string()),
            _ => (
                n["id"].as_str().unwrap_or("").into(),
                n["label"]
                    .as_str()
                    .or(n["id"].as_str())
                    .unwrap_or("")
                    .into(),
                n["shape"].as_str().unwrap_or("round").into(),
            ),
        };
        let l = l.replace('"', "'").replace('\n', "<br/>");
        let node = match sh.as_str() {
            "diamond" => format!("{{\"{l}\"}}"),
            "circle" => format!("((\"{l}\"))"),
            "db" | "database" | "cylinder" => format!("[(\"{l}\")]"),
            "rect" | "box" => format!("[\"{l}\"]"),
            "pill" | "terminal" => format!("([\"{l}\"])"),
            _ => format!("(\"{l}\")"),
        };
        s.push_str(&format!("  {}{node}\n", id(&i)));
    }
    for e in spec["edges"].as_array().cloned().unwrap_or_default() {
        let (f, t, l) = match &e {
            Value::Array(a) => (
                a[0].as_str().unwrap_or("").to_string(),
                a[1].as_str().unwrap_or("").to_string(),
                a.get(2).and_then(|x| x.as_str()).unwrap_or("").to_string(),
            ),
            _ => (
                e["from"].as_str().unwrap_or("").into(),
                e["to"].as_str().unwrap_or("").into(),
                e["label"].as_str().unwrap_or("").into(),
            ),
        };
        let arrow = if e["style"].as_str() == Some("dashed") {
            "-.->"
        } else {
            "-->"
        };
        if l.is_empty() {
            s.push_str(&format!("  {} {arrow} {}\n", id(&f), id(&t)));
        } else {
            s.push_str(&format!(
                "  {} {arrow}|\"{}\"| {}\n",
                id(&f),
                l.replace('"', "'"),
                id(&t)
            ));
        }
    }
    s
}

pub fn wrap_html(svg: &str, title: &str) -> String {
    format!(
        r#"<!DOCTYPE html><html lang="pt-BR"><head><meta charset="utf-8"><title>{t}</title><style>html,body{{margin:0;background:#fff}}svg{{display:block;max-width:100%;height:auto;margin:0 auto}}@page{{size:auto;margin:10mm}}</style></head><body>{svg}</body></html>"#,
        t = esc(title)
    )
}

async fn chrome_screenshot(
    html: &str,
    out: &Path,
    w: u32,
    h: u32,
    chrome_cfg: &Option<String>,
) -> Result<()> {
    let chrome = chrome_cfg
        .clone()
        .map(std::path::PathBuf::from)
        .filter(|p| p.exists())
        .or_else(crate::docs::find_chrome)
        .ok_or_else(|| anyhow!("Chrome/Edge não encontrado para gerar PNG"))?;
    let tmp = std::env::temp_dir().join(format!(
        "iam-png-{}",
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    ));
    std::fs::create_dir_all(&tmp)?;
    let hp = tmp.join("d.html");
    std::fs::write(&hp, html)?;
    let mut cmd = tokio::process::Command::new(chrome);
    cmd.args([
        "--headless=new",
        "--disable-gpu",
        "--hide-scrollbars",
        "--force-device-scale-factor=2",
    ])
    .arg(format!("--user-data-dir={}", tmp.join("p").display()))
    .arg(format!("--window-size={w},{h}"))
    .arg(format!("--screenshot={}", out.display()));
    #[cfg(unix)]
    {
        if crate::tools::browser::is_root() {
            cmd.arg("--no-sandbox");
        }
    }
    cmd.arg(format!(
        "file:///{}",
        hp.display()
            .to_string()
            .replace('\\', "/")
            .trim_start_matches('/')
    ));
    cmd.stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    tokio::time::timeout(std::time::Duration::from_secs(90), cmd.status())
        .await
        .map_err(|_| anyhow!("Chrome não respondeu"))??;
    let _ = std::fs::remove_dir_all(&tmp);
    if !out.exists() {
        bail!("falha ao gerar PNG");
    }
    Ok(())
}

pub async fn save(spec: &Value, out: &Path, chrome: &Option<String>) -> Result<String> {
    let ext = out
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_else(|| "svg".into());
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d)?;
    }
    let title = spec["title"].as_str().unwrap_or("Diagrama");
    if ext == "mmd" || ext == "mermaid" {
        std::fs::write(out, to_mermaid(spec))?;
        return Ok(format!("Mermaid salvo: {}", out.display()));
    }
    let svg = render_svg(spec)?;
    let dims = regex::Regex::new(r#"width="(\d+)" height="(\d+)""#)
        .unwrap()
        .captures(&svg)
        .map(|c| {
            (
                c[1].parse::<u32>().unwrap_or(1200),
                c[2].parse::<u32>().unwrap_or(800),
            )
        })
        .unwrap_or((1200, 800));
    match ext.as_str() {
        "svg" => std::fs::write(out, &svg)?,
        "html" | "htm" => std::fs::write(out, wrap_html(&svg, title))?,
        "png" => chrome_screenshot(&wrap_html(&svg, title), out, dims.0, dims.1, chrome).await?,
        "pdf" => crate::docs::html_to_pdf(&wrap_html(&svg, title), out, chrome).await?,
        other => bail!("formato .{other} não suportado (use svg, png, pdf, html ou mmd)"),
    }
    Ok(format!(
        "Diagrama criado: {} ({}×{})",
        out.display(),
        dims.0,
        dims.1
    ))
}

pub struct CreateDiagram;

#[async_trait]
impl Tool for CreateDiagram {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "create_diagram".into(),
            description: "Cria diagramas visuais e salva como .svg/.png/.pdf/.html/.mmd (Mermaid). Dois modos:\n\
                1) ER de banco: {\"type\":\"er\",\"tables\":[{\"name\":\"pedidos\",\"columns\":[{\"name\":\"id\",\"type\":\"INT\",\"pk\":true},{\"name\":\"cliente_id\",\"type\":\"INT\",\"fk\":\"clientes.id\"}]}]}\n\
                2) Grafo/fluxo/arquitetura: {\"nodes\":[{\"id\":\"api\",\"label\":\"API\",\"shape\":\"round|rect|pill|diamond|circle|db|note\",\"group\":\"backend\",\"color\":\"#E76F51\"}],\"edges\":[{\"from\":\"api\",\"to\":\"db\",\"label\":\"SQL\",\"style\":\"dashed\"}],\"groups\":[{\"id\":\"backend\",\"label\":\"Backend\",\"color\":\"#2A9D8F\"}]}\n\
                Opções: title, direction (TB|LR), colored (false = monocromático), palette (oceano, esmeralda, grafite, corporativo, terra, violeta, mono). \
                Para o esquema de um banco existente use a ferramenta sql com action=schema e diagram_path."
                .into(),
            parameters: json!({"type":"object","properties":{
                "path":{"type":"string","description":"Arquivo de saída; a extensão define o formato"},
                "spec":{"type":"object","description":"Especificação do diagrama (tables ou nodes/edges)"}
            },"required":["path","spec"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Write
    }
    fn subject(&self, a: &Value) -> String {
        a["path"].as_str().unwrap_or("").into()
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let out = ctx.resolve(arg_str(&a, "path")?);
        let spec = match &a["spec"] {
            Value::String(s) => serde_json::from_str(s)?,
            Value::Object(_) => a["spec"].clone(),
            _ => a.clone(),
        };
        save(&spec, &out, &ctx.cfg.browser.chrome_path).await
    }
}
