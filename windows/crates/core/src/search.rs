use crate::normalizer::Direction;
use crate::{uti, Catalog, TextNormalizer, Tool};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct SearchResult {
    pub tool: Tool,
    pub score: f64,
}

struct Entry {
    tool: Tool,
    /// stem → importance within this tool
    weights: HashMap<String, f64>,
    phrases: Vec<Vec<String>>,
    directions: Vec<Direction>,
    excludes: HashSet<String>,
    objects: HashSet<String>,
    name_stems: Vec<String>,
}

/// Offline, deterministic "I need to…" matcher. No ML: synonyms + stemming + fuzzy token
/// matching + IDF weighting + hand-written example phrases per tool.
pub struct IntentSearch {
    pub normalizer: TextNormalizer,
    entries: Vec<Entry>,
    vocabulary: Vec<String>,
    idf: HashMap<String, f64>,
    default_idf: f64,
}

impl IntentSearch {
    pub fn new(catalog: &Catalog) -> Self {
        let normalizer = TextNormalizer::new(&catalog.synonyms);
        let entries: Vec<Entry> = catalog
            .tools
            .iter()
            .map(|tool| {
                let mut weights: HashMap<String, f64> = HashMap::new();
                let mut add = |text: &str, w: f64| {
                    for s in normalizer.stems(text) {
                        let e = weights.entry(s).or_insert(0.0);
                        if w > *e {
                            *e = w;
                        }
                    }
                };
                tool.phrases.iter().for_each(|p| add(p, 1.0));
                tool.objects.iter().for_each(|p| add(p, 1.5));
                tool.keywords.iter().for_each(|p| add(p, 2.0));
                add(&tool.name, 3.0);
                Entry {
                    tool: tool.clone(),
                    weights,
                    phrases: tool
                        .phrases
                        .iter()
                        .map(|p| {
                            let mut v: Vec<String> =
                                normalizer.stems(p).into_iter().collect::<HashSet<_>>().into_iter().collect();
                            v.sort();
                            v
                        })
                        .filter(|p| !p.is_empty())
                        .collect(),
                    directions: tool.phrases.iter().filter_map(|p| normalizer.direction(p)).collect(),
                    excludes: tool.excludes.iter().flat_map(|e| normalizer.stems(e)).collect(),
                    objects: tool.objects.iter().flat_map(|e| normalizer.stems(e)).collect(),
                    name_stems: normalizer.stems(&tool.name),
                }
            })
            .collect();

        let mut df: HashMap<String, usize> = HashMap::new();
        for e in &entries {
            for s in e.weights.keys() {
                *df.entry(s.clone()).or_insert(0) += 1;
            }
        }
        let n = entries.len() as f64;
        let idf: HashMap<String, f64> = df.iter().map(|(k, v)| (k.clone(), (1.0 + n / *v as f64).ln())).collect();
        // Sorted so that ties between equally similar stems always break the same way.
        let mut vocabulary: Vec<String> = df.into_keys().collect();
        vocabulary.sort();
        IntentSearch { normalizer, entries, vocabulary, idf, default_idf: (1.0 + n).ln() }
    }

    /// `file_types`: for each file the user dropped in, the types it conforms to (`uti::types_of`);
    /// boosts tools that accept them.
    pub fn search(&self, query: &str, file_types: &[Vec<&str>], limit: usize) -> Vec<SearchResult> {
        let mut q: Vec<String> = Vec::new();
        for s in self.normalizer.stems(query) {
            if !q.contains(&s) {
                q.push(s);
            }
        }

        if q.is_empty() {
            if file_types.is_empty() {
                return Vec::new();
            }
            return self
                .entries
                .iter()
                .filter(|e| Self::accepts(e, file_types))
                .map(|e| SearchResult { tool: e.tool.clone(), score: 0.5 })
                .take(limit * 3)
                .collect();
        }

        // For each query token, which vocabulary stems does it plausibly mean, and how strongly?
        let candidates: Vec<Vec<(&str, f64)>> = q
            .iter()
            .map(|token| {
                self.vocabulary
                    .iter()
                    .filter_map(|v| {
                        let s = Self::similarity(token, v);
                        (s > 0.0).then_some((v.as_str(), s))
                    })
                    .collect()
            })
            .collect();
        // Best similarity of any query token to each vocabulary stem.
        let mut qmap: HashMap<&str, f64> = HashMap::new();
        for list in &candidates {
            for (stem, sim) in list {
                let e = qmap.entry(stem).or_insert(0.0);
                if *sim > *e {
                    *e = *sim;
                }
            }
        }
        let q_idf: Vec<f64> = candidates
            .iter()
            .map(|list| {
                let mut best: Option<(&str, f64)> = None;
                for c in list {
                    if best.map_or(true, |b| c.1 > b.1) {
                        best = Some(*c);
                    }
                }
                best.map(|b| *self.idf.get(b.0).unwrap_or(&self.default_idf)).unwrap_or(self.default_idf)
            })
            .collect();
        let q_set: HashSet<&str> = q.iter().map(String::as_str).collect();
        let q_dir = self.normalizer.direction(query);
        let disjoint = |a: &HashSet<String>, b: &HashSet<String>| a.is_disjoint(b);

        let mut results: Vec<SearchResult> = Vec::new();
        for e in &self.entries {
            // 1. Coverage: how much of the query (IDF-weighted) this tool explains.
            let (mut covered, mut total) = (0.0, 0.0);
            for (i, list) in candidates.iter().enumerate() {
                let (mut best, mut best_idf) = (0.0, q_idf[i]);
                for (stem, sim) in list {
                    let Some(w) = e.weights.get(*stem) else { continue };
                    let hit = sim * (0.6 + 0.4 * w.min(3.0) / 3.0);
                    if hit > best {
                        best = hit;
                        best_idf = *self.idf.get(*stem).unwrap_or(&q_idf[i]);
                    }
                }
                covered += best * best_idf;
                total += best_idf;
            }
            let coverage = if total > 0.0 { covered / total } else { 0.0 };
            if coverage == 0.0 {
                continue;
            }

            // 2. Best example-phrase overlap (Dice coefficient with fuzzy hits).
            let mut phrase: f64 = 0.0;
            for p in &e.phrases {
                let overlap: f64 = p.iter().map(|s| qmap.get(s.as_str()).copied().unwrap_or(0.0)).sum();
                phrase = phrase.max(2.0 * overlap / (q.len() + p.len()) as f64);
            }

            let mut score = 0.55 * coverage + 0.45 * phrase.min(1.0);
            // "pdf to jpg" must not pick "jpg to pdf".
            let (mut same, mut reversed) = (false, false);
            if let Some((qf, qt)) = &q_dir {
                same = e.directions.iter().any(|(f, t)| !disjoint(f, qf) && !disjoint(t, qt));
                reversed = e.directions.iter().any(|(f, t)| !disjoint(f, qt) && !disjoint(t, qf));
            }
            // Name stems drop "to", so a reversed query can spell out the other tool's name.
            if q == e.name_stems && (same || !reversed) {
                score += 0.3;
            }
            if q.iter().any(|s| e.objects.contains(s)) {
                score += 0.05;
            }
            // A tool's own example phrase isn't penalised for containing an excluded word.
            if q.iter().any(|s| e.excludes.contains(s))
                && !e.phrases.iter().any(|p| p.len() == q_set.len() && p.iter().all(|s| q_set.contains(s.as_str())))
            {
                score *= 0.35;
            }
            if same {
                score += 0.15;
            } else if reversed {
                score -= 0.25;
            }
            if !file_types.is_empty() {
                score = if Self::accepts(e, file_types) { score + 0.15 } else { score * 0.5 };
            }

            if score > 0.2 {
                results.push(SearchResult { tool: e.tool.clone(), score });
            }
        }

        results.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap().then_with(|| a.tool.name.cmp(&b.tool.name)));
        // Drop results far below the leader so a confident match isn't buried in noise.
        if let Some(top) = results.first().map(|r| r.score) {
            results.retain(|r| r.score >= top * 0.45);
        }
        results.truncate(limit);
        results
    }

    fn accepts(e: &Entry, files: &[Vec<&str>]) -> bool {
        files.iter().any(|types| e.tool.accepts.iter().any(|a| uti::conforms(types, a)))
    }

    // MARK: Fuzzy token similarity

    pub fn similarity(q: &str, v: &str) -> f64 {
        if q == v {
            return 1.0;
        }
        let (qc, vc) = (q.chars().count(), v.chars().count());
        if qc >= 3 && v.starts_with(q) {
            return 0.85 * qc as f64 / qc.max(vc.min(qc + 4)) as f64;
        }
        if vc >= 4 && q.starts_with(v) {
            return 0.75;
        }
        let m = qc.min(vc);
        if m < 3 || qc.abs_diff(vc) > 2 {
            return 0.0;
        }
        let d = Self::edit_distance(q, v, 2);
        // Short stems ("meg" for "merg"): one edit, same first letter, other side longer.
        if m == 3 {
            return if d == 1 && q.chars().next() == v.chars().next() && qc.max(vc) >= 4 { 0.6 } else { 0.0 };
        }
        if d <= 1 {
            return 0.75;
        }
        if d == 2 && m >= 7 {
            return 0.6;
        }
        0.0
    }

    /// Optimal string alignment distance (Levenshtein + adjacent transpositions), capped at `limit + 1`.
    fn edit_distance(a: &str, b: &str, limit: usize) -> usize {
        let a: Vec<char> = a.chars().collect();
        let b: Vec<char> = b.chars().collect();
        let mut prev2 = vec![0usize; b.len() + 1];
        let mut prev: Vec<usize> = (0..=b.len()).collect();
        let mut cur = prev.clone();
        for i in 1..=a.len() {
            cur[0] = i;
            let mut row_min = cur[0];
            for j in 1..=b.len() {
                let cost = usize::from(a[i - 1] != b[j - 1]);
                cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    cur[j] = cur[j].min(prev2[j - 2] + 1);
                }
                row_min = row_min.min(cur[j]);
            }
            if row_min > limit {
                return limit + 1;
            }
            prev2 = prev.clone();
            prev = cur.clone();
        }
        prev[b.len()]
    }
}
