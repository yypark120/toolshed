//! Finding the tables on a page, for PDF to CSV.
//!
//! The Mac app asks Vision for the tables of a rendered page. Windows has no such thing, so they
//! are worked out from geometry: the words and where they sit (from the page's own text, or from
//! recognizing a scan), and the ruling lines and cell shading seen on the rendered page.
//!
//! * A ruled grid gives its columns and rows directly.
//! * Without one, consecutive text lines split into pieces by wide gaps, whose pieces line up,
//!   are a table.
//!
//! All positions are in points on the displayed page, from its top left.

use crate::bitmap::Bitmap;

#[derive(Debug, Clone)]
pub struct Word {
    pub text: String,
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Word {
    fn cx(&self) -> f64 {
        (self.x0 + self.x1) / 2.0
    }
    fn cy(&self) -> f64 {
        (self.y0 + self.y1) / 2.0
    }
    fn height(&self) -> f64 {
        (self.y1 - self.y0).max(1.0)
    }
}

/// A straight edge: `at` is its y (horizontal) or x (vertical), `from`…`to` the other way.
#[derive(Debug, Clone, Copy)]
pub struct Edge {
    pub at: f64,
    pub from: f64,
    pub to: f64,
}

#[derive(Debug, Default)]
pub struct Edges {
    pub horizontal: Vec<Edge>,
    pub vertical: Vec<Edge>,
}

/// A table as rows of cells, and where it starts on the page.
struct Table {
    top: f64,
    left: f64,
    rows: Vec<Vec<String>>,
}

// MARK: Lines on the rendered page

/// How much two neighbouring pixels must differ to be an edge. A light gray rule on white passes;
/// the faint shading of alternate rows doesn't.
const CONTRAST: i32 = 24;

/// The long straight edges of a rendered page: ruling lines and the borders of shaded cells.
/// `scale` is pixels per point.
pub fn edges(image: &Bitmap, scale: f64) -> Edges {
    let (w, h) = (image.width as usize, image.height as usize);
    let gray: Vec<u8> = image.data.chunks_exact(4).map(|p| ((p[0] as u32 * 29 + p[1] as u32 * 150 + p[2] as u32 * 77) >> 8) as u8).collect();
    let horizontal = scan(h, w, (14.0 * scale) as usize, scale, |row, i| (gray[row * w + i] as i32 - gray[(row - 1) * w + i] as i32).abs() > CONTRAST);
    let vertical = scan(w, h, (11.0 * scale) as usize, scale, |col, i| (gray[i * w + col] as i32 - gray[i * w + col - 1] as i32).abs() > CONTRAST);
    Edges { horizontal, vertical }
}

fn scan(lines: usize, length: usize, minimum: usize, scale: f64, edge: impl Fn(usize, usize) -> bool) -> Vec<Edge> {
    // (line, from, to) in pixels
    let mut found: Vec<(usize, usize, usize, usize)> = Vec::new(); // first line, last line, from, to
    let mut open: Vec<usize> = Vec::new();
    for line in 1..lines {
        let mut runs = Vec::new();
        let (mut start, mut last) = (None::<usize>, 0);
        for i in 0..=length {
            if i < length && edge(line, i) {
                start.get_or_insert(i);
                last = i;
            } else if let Some(s) = start {
                if i >= length || i - last > 2 {
                    if last + 1 - s >= minimum {
                        runs.push((s, last + 1));
                    }
                    start = None;
                }
            }
        }
        // Join runs to the edge they continue on the lines just above.
        open.retain(|&k| line - found[k].1 <= 2);
        for (from, to) in runs {
            let same = open.iter().copied().find(|&k| {
                let (_, _, a, b) = found[k];
                to.min(b).saturating_sub(from.max(a)) * 2 > (to - from).min(b - a)
            });
            match same {
                Some(k) => {
                    let e = &mut found[k];
                    (e.1, e.2, e.3) = (line, e.2.min(from), e.3.max(to));
                }
                None => {
                    open.push(found.len());
                    found.push((line, line, from, to));
                }
            }
        }
        // A picture or a pattern, not a table.
        if found.len() > 6000 {
            return Vec::new();
        }
    }
    found.into_iter().map(|(a, b, from, to)| Edge { at: (a + b) as f64 / 2.0 / scale, from: from as f64 / scale, to: to as f64 / scale }).collect()
}

// MARK: Recognized lines

/// Recognition reads a whole line at once and only estimates where its words are, which can close
/// up the gap between two cells. This moves the words of one line to the ink actually on the page.
/// `words` are in pixels of `image`.
pub fn snap_to_ink(image: &Bitmap, words: &mut [Word]) {
    let clamp = |v: f64, max: u32| v.max(0.0).min(max as f64) as usize;
    let (left, right) = words.iter().fold((f64::INFINITY, 0.0f64), |(a, b), w| (a.min(w.x0), b.max(w.x1)));
    let (top, bottom) = words.iter().fold((f64::INFINITY, 0.0f64), |(a, b), w| (a.min(w.y0), b.max(w.y1)));
    let height = bottom - top;
    // A little wider than the estimate, but not so far as to reach the next line or column.
    let (left, right) = (clamp(left - height * 0.3, image.width), clamp(right + height * 0.3, image.width));
    let (top, bottom) = (clamp(top + height * 0.15, image.height), clamp(bottom - height * 0.15, image.height));
    if left >= right || top >= bottom {
        return;
    }
    let width = image.width as usize;
    let gray = |x: usize, y: usize| {
        let p = &image.data[(y * width + x) * 4..(y * width + x) * 4 + 3];
        ((p[0] as u32 * 29 + p[1] as u32 * 150 + p[2] as u32 * 77) >> 8) as i32
    };
    // Ink is a column whose pixels aren't all alike: dark on light, or light on a dark fill.
    let inked: Vec<bool> = (left..right)
        .map(|x| {
            let (low, high) = (top..bottom).fold((255, 0), |(a, b), y| (a.min(gray(x, y)), b.max(gray(x, y))));
            high - low > 60
        })
        .collect();
    let mut runs: Vec<(f64, f64)> = Vec::new();
    for (i, _) in inked.iter().enumerate().filter(|(_, ink)| **ink) {
        let x = (left + i) as f64;
        match runs.last_mut() {
            Some(run) if x - run.1 <= height * 0.7 => run.1 = x + 1.0,
            _ => runs.push((x, x + 1.0)),
        }
    }
    if runs.len() < 2 {
        return;
    }
    // Each word goes to the run nearest its middle.
    let nearest = |x: f64| {
        let distance = |r: &(f64, f64)| (r.0 - x).max(x - r.1).max(0.0);
        (0..runs.len()).min_by(|&a, &b| distance(&runs[a]).total_cmp(&distance(&runs[b]))).unwrap_or(0)
    };
    let home: Vec<usize> = words.iter().map(|w| nearest(w.cx())).collect();
    for (i, word) in words.iter_mut().enumerate() {
        let run = runs[home[i]];
        let first = i == 0 || home[i - 1] != home[i];
        let last = i + 1 == home.len() || home[i + 1] != home[i];
        word.x0 = if first { run.0 } else { word.x0.clamp(run.0, run.1) };
        word.x1 = if last { run.1 } else { word.x1.clamp(word.x0, run.1) };
    }
}

// MARK: Ruled grids

const TOUCH: f64 = 4.0;

struct Grid {
    xs: Vec<f64>,
    ys: Vec<f64>,
    verticals: Vec<Edge>,
}

/// Sorted positions, with those closer than a few points merged.
fn positions(values: impl Iterator<Item = f64>) -> Vec<f64> {
    let mut v: Vec<f64> = values.collect();
    v.sort_by(f64::total_cmp);
    let mut out: Vec<f64> = Vec::new();
    let mut previous = f64::NEG_INFINITY;
    for x in v {
        if x - previous > TOUCH {
            out.push(x);
        }
        previous = x;
    }
    out
}

/// Crossing or touching edges that form at least two rows and two columns.
fn grids(edges: &Edges) -> Vec<Grid> {
    let (h, v) = (&edges.horizontal, &edges.vertical);
    let mut parent: Vec<usize> = (0..h.len() + v.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for (i, a) in h.iter().enumerate() {
        for (j, b) in v.iter().enumerate() {
            if b.at >= a.from - TOUCH && b.at <= a.to + TOUCH && a.at >= b.from - TOUCH && a.at <= b.to + TOUCH {
                let (x, y) = (root(&mut parent, i), root(&mut parent, h.len() + j));
                parent[x] = y;
            }
        }
    }
    let mut groups: std::collections::BTreeMap<usize, (Vec<Edge>, Vec<Edge>)> = Default::default();
    for i in 0..parent.len() {
        let r = root(&mut parent, i);
        let group = groups.entry(r).or_default();
        if i < h.len() {
            group.0.push(h[i]);
        } else {
            group.1.push(v[i - h.len()]);
        }
    }
    groups
        .into_values()
        .filter_map(|(h, v)| {
            let xs = positions(v.iter().map(|e| e.at));
            let ys = positions(h.iter().map(|e| e.at));
            (xs.len() >= 3 && ys.len() >= 3).then_some(Grid { xs, ys, verticals: v })
        })
        .collect()
}

// MARK: Lines of text

/// Words on the same line, left to right; lines top to bottom.
fn text_lines(mut words: Vec<Word>) -> Vec<Vec<Word>> {
    words.sort_by(|a, b| a.cy().total_cmp(&b.cy()));
    let mut lines: Vec<(f64, f64, Vec<Word>)> = Vec::new(); // centre, height, words
    for word in words {
        match lines.last_mut() {
            Some((cy, height, line)) if (word.cy() - *cy).abs() < height.min(word.height()) * 0.5 => {
                let n = line.len() as f64;
                *cy = (*cy * n + word.cy()) / (n + 1.0);
                *height = height.max(word.height());
                line.push(word);
            }
            _ => lines.push((word.cy(), word.height(), vec![word])),
        }
    }
    lines
        .into_iter()
        .map(|(_, _, mut line)| {
            line.sort_by(|a, b| a.x0.total_cmp(&b.x0));
            line
        })
        .collect()
}

#[derive(Debug, Clone)]
struct Piece {
    text: String,
    x0: f64,
    x1: f64,
}

#[derive(Debug, Clone)]
struct Row {
    pieces: Vec<Piece>,
    top: f64,
    bottom: f64,
}

/// A line cut where the gap is too wide to be a space, or where `barrier` says a rule stands.
fn pieces(line: &[Word], barrier: impl Fn(f64, f64, f64) -> bool) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    for word in line {
        match out.last_mut() {
            Some(last) if word.x0 - last.x1 <= word.height() * 0.9 && !barrier(last.x1, word.x0, word.cy()) => {
                last.text.push(' ');
                last.text.push_str(&word.text);
                last.x1 = last.x1.max(word.x1);
            }
            _ => out.push(Piece { text: word.text.clone(), x0: word.x0, x1: word.x1 }),
        }
    }
    out
}

fn join(cell: &mut String, text: &str) {
    if !cell.is_empty() {
        cell.push(' ');
    }
    cell.push_str(text);
}

/// The rows of a ruled grid. `words` are those inside it.
fn grid_table(grid: &Grid, words: Vec<Word>) -> Option<Table> {
    let columns = grid.xs.len() - 1;
    let column = |x: f64| grid.xs.partition_point(|&edge| edge <= x).saturating_sub(1).min(columns - 1);
    let barrier = |a: f64, b: f64, y: f64| grid.verticals.iter().any(|e| e.at > a - 1.0 && e.at < b + 1.0 && y >= e.from && y <= e.to);

    // Each ruled band's text lines as cells.
    let mut bands: Vec<Vec<Vec<String>>> = Vec::new();
    for y in grid.ys.windows(2) {
        let inside: Vec<Word> = words.iter().filter(|w| w.cy() >= y[0] && w.cy() < y[1]).cloned().collect();
        let lines = text_lines(inside)
            .iter()
            .map(|line| {
                let mut cells = vec![String::new(); columns];
                for p in pieces(line, barrier) {
                    join(&mut cells[column((p.x0 + p.x1) / 2.0)], &p.text);
                }
                cells
            })
            .collect::<Vec<_>>();
        // A sliver between two borders is not a row.
        if !lines.is_empty() || y[1] - y[0] >= 8.0 {
            bands.push(lines);
        }
    }

    // Statements often rule the columns and the header but not the rows: a band holding several
    // full lines is then several rows, and a line with only one cell carries on the one above.
    let full = |cells: &[String]| cells.iter().filter(|c| !c.is_empty()).count() >= 2;
    let few = bands.len() <= 2;
    let mut rows = Vec::new();
    for lines in bands {
        let full_lines = lines.iter().filter(|l| full(l)).count();
        let split = full_lines >= 4 || (few && full_lines >= 2);
        let mut band: Vec<Vec<String>> = Vec::new();
        for line in lines {
            match band.last_mut() {
                Some(previous) if !split || !full(&line) => {
                    for (cell, text) in previous.iter_mut().zip(line) {
                        if !text.is_empty() {
                            join(cell, &text);
                        }
                    }
                }
                _ => band.push(line),
            }
        }
        if band.is_empty() {
            band.push(vec![String::new(); columns]);
        }
        rows.append(&mut band);
    }

    // Borders drawn twice leave narrow empty columns.
    let keep: Vec<bool> = (0..columns).map(|c| grid.xs[c + 1] - grid.xs[c] >= 8.0 || rows.iter().any(|r| !r[c].is_empty())).collect();
    for row in &mut rows {
        let mut c = 0;
        row.retain(|_| {
            c += 1;
            keep[c - 1]
        });
    }
    let used_rows = rows.iter().filter(|r| r.iter().any(|c| !c.is_empty())).count();
    let used_columns = (0..keep.iter().filter(|k| **k).count()).filter(|&c| rows.iter().any(|r| !r[c].is_empty())).count();
    (used_rows >= 2 && used_columns >= 2).then(|| Table { top: grid.ys[0], left: grid.xs[0], rows })
}

// MARK: Tables without a grid

fn overlap(a0: f64, a1: f64, b0: f64, b1: f64) -> f64 {
    a1.min(b1) - a0.max(b0)
}

/// Where the columns of a run of rows lie. A piece that reaches over two pieces of another row
/// (a heading across columns) doesn't count.
fn columns_of(rows: &[Row]) -> Vec<(f64, f64)> {
    let spans = |p: &Piece| rows.iter().any(|r| r.pieces.iter().filter(|q| overlap(p.x0, p.x1, q.x0, q.x1) > 0.0).count() >= 2);
    let mut intervals: Vec<(f64, f64)> = rows.iter().filter(|r| r.pieces.len() >= 2).flat_map(|r| r.pieces.iter().filter(|p| !spans(p)).map(|p| (p.x0, p.x1))).collect();
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (a, b) in intervals {
        match out.last_mut() {
            Some(last) if a <= last.1 + 1.0 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// The column a piece belongs to: the one it overlaps most, or else the nearest.
fn column_of(columns: &[(f64, f64)], p: &Piece) -> usize {
    // A heading across several columns goes in the first of them.
    if let Some(first) = columns.iter().position(|c| overlap(p.x0, p.x1, c.0, c.1) > 0.0) {
        return first;
    }
    let middle = (p.x0 + p.x1) / 2.0;
    let distance = |c: &(f64, f64)| (c.0 - middle).max(middle - c.1).max(0.0);
    (0..columns.len()).min_by(|&a, &b| distance(&columns[a]).total_cmp(&distance(&columns[b]))).unwrap_or(0)
}

fn is_marker(text: &str) -> bool {
    let t = text.trim();
    matches!(t, "•" | "◦" | "▪" | "–" | "-" | "*" | "·" | "○" | "●")
        || t.strip_suffix(['.', ')']).is_some_and(|n| !n.is_empty() && n.len() <= 3 && (n.chars().all(|c| c.is_ascii_digit()) || n.len() == 1))
}

fn aligned_table(block: &[Row]) -> Option<Table> {
    let columns = columns_of(block);
    if columns.len() < 2 || block.iter().filter(|r| r.pieces.len() >= 2).count() < 2 {
        return None;
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut previous_bottom = f64::NEG_INFINITY;
    for row in block {
        let mut cells = vec![String::new(); columns.len()];
        for p in &row.pieces {
            join(&mut cells[column_of(&columns, p)], &p.text);
        }
        // Text wrapped inside a cell: one piece, hard under the row above, not in the first column.
        let wrapped = row.pieces.len() == 1 && cells[0].is_empty() && row.top - previous_bottom < (row.bottom - row.top) * 0.35;
        previous_bottom = row.bottom;
        match rows.last_mut() {
            Some(last) if wrapped => {
                for (cell, text) in last.iter_mut().zip(cells) {
                    if !text.is_empty() {
                        join(cell, &text);
                    }
                }
            }
            _ => rows.push(cells),
        }
    }

    // Two columns of running text line up too: their cells are long.
    let long = (0..columns.len())
        .filter(|&c| {
            let mut lengths: Vec<usize> = rows.iter().map(|r| r[c].chars().count()).filter(|&n| n > 0).collect();
            lengths.sort_unstable();
            lengths.get(lengths.len() / 2).is_some_and(|&n| n > 40)
        })
        .count();
    if long * 2 >= columns.len() {
        return None;
    }
    // A bulleted or numbered list is not a table.
    if columns.len() == 2 && rows.iter().all(|r| r[0].is_empty() || is_marker(&r[0])) {
        return None;
    }
    let left = columns[0].0;
    Some(Table { top: block[0].top, left, rows })
}

/// Runs of lines that look like rows.
fn aligned_tables(words: Vec<Word>) -> Vec<Table> {
    let rows: Vec<Row> = text_lines(words)
        .iter()
        .map(|line| Row {
            top: line.iter().map(|w| w.y0).fold(f64::INFINITY, f64::min),
            bottom: line.iter().map(|w| w.y1).fold(0.0, f64::max),
            pieces: pieces(line, |_, _, _| false),
        })
        .collect();

    let mut out = Vec::new();
    let mut block: Vec<Row> = Vec::new();
    let finish = |block: &mut Vec<Row>, out: &mut Vec<Table>| {
        // Single lines trailing after the last full row belong to the text that follows.
        while block.len() > 1 && block.last().is_some_and(|r| r.pieces.len() < 2) {
            let last = &block[block.len() - 1];
            let height = last.bottom - last.top;
            if last.top - block[block.len() - 2].bottom < height * 0.35 {
                break; // a wrapped last cell
            }
            block.pop();
        }
        out.extend(aligned_table(block));
        block.clear();
    };
    for row in rows {
        if let Some(previous) = block.last() {
            let height = (row.bottom - row.top).max(previous.bottom - previous.top);
            // A lone line set well apart is a heading or a paragraph, not a row.
            let far = row.top - previous.bottom > height * if row.pieces.len() == 1 { 1.15 } else { 2.6 };
            // A single piece stays in the table only while it keeps to one column.
            let runs_across = row.pieces.len() == 1 && {
                let p = &row.pieces[0];
                columns_of(&block).iter().filter(|c| overlap(p.x0, p.x1, c.0, c.1) > 0.0).count() >= 2
            };
            if far || runs_across {
                finish(&mut block, &mut out);
            }
        }
        if !block.is_empty() || row.pieces.len() >= 2 {
            block.push(row);
        }
    }
    finish(&mut block, &mut out);
    out
}

// MARK: One page

/// The tables on a page, top to bottom, each as rows of cells.
pub fn find(words: Vec<Word>, edges: &Edges) -> Vec<Vec<Vec<String>>> {
    let mut rest = words;
    let mut tables = Vec::new();
    for grid in grids(edges) {
        let (left, right) = (grid.xs[0], grid.xs[grid.xs.len() - 1]);
        let (top, bottom) = (grid.ys[0], grid.ys[grid.ys.len() - 1]);
        let (inside, outside): (Vec<Word>, Vec<Word>) = rest.iter().cloned().partition(|w| w.cx() > left && w.cx() < right && w.cy() > top && w.cy() < bottom);
        if let Some(table) = grid_table(&grid, inside) {
            tables.push(table);
            rest = outside;
        }
    }
    tables.extend(aligned_tables(rest));
    tables.sort_by(|a, b| a.top.total_cmp(&b.top).then(a.left.total_cmp(&b.left)));
    tables.into_iter().map(|t| t.rows).collect()
}

// MARK: CSV

pub fn csv(rows: &[Vec<String>]) -> String {
    let mut out = String::new();
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let mut value = cell.replace('\n', " ");
            // A spreadsheet would run a cell starting like this as a formula; plain numbers are left alone.
            if value.starts_with(['=', '+', '-', '@']) && !is_number(&value.replace(',', "")) {
                value.insert(0, '\'');
            }
            if value.contains([',', '"', '\r']) {
                out.push('"');
                out.push_str(&value.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(&value);
            }
        }
        out.push_str("\r\n");
    }
    out
}

/// What Swift's `Double(_:)` takes: no spaces, no currency signs.
fn is_number(text: &str) -> bool {
    text.parse::<f64>().is_ok()
}
