//! report.html: one self-contained page per run (no scripts or styles fetched from anywhere),
//! readable in any browser and safe to attach to an issue or a CI artifact. It shows what
//! needs a look first, then the dialer x listener grid, timings, machine load and images.
use crate::results::measurements::{Measurements, Stats};
use crate::results::report::RunReport;
use crate::run::runner::TestResult;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

/// Verdicts in the order the page shows them, with what each means.
pub const VERDICTS: &[(&str, &str)] = &[
    ("fail", "failed twice; see the phase"),
    ("timeout", "the dialer did not finish in time, twice"),
    ("infra", "a container could not start (image missing?)"),
    ("flaky", "failed, then passed on the rerun"),
    ("xpass", "expected to fail, but passed: remove it from expectations.yaml"),
    ("known-fail", "expected to fail, and still failing"),
    ("unsupported", "an image said it does not support this combination"),
    ("pass", "worked first time"),
    ("not-run", "never started: the run was stopped"),
];

/// Verdicts that need someone to look, worst first.
const LOOK: &[&str] = &["fail", "timeout", "infra", "flaky", "xpass"];

pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            _ => o.push(c),
        }
    }
    o
}

fn rank(v: &str) -> usize {
    VERDICTS.iter().position(|(x, _)| *x == v).unwrap_or(VERDICTS.len())
}

/// The last `lines` lines of a log, reading at most its last 64 KB.
fn tail(path: &str, lines: usize) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(64 * 1024))).ok()?;
    let mut buf = vec![];
    f.read_to_end(&mut buf).ok()?;
    let s = crate::results::report::plain(&String::from_utf8_lossy(&buf));
    let v: Vec<&str> = s.lines().collect();
    let t = v[v.len().saturating_sub(lines)..].join("\n");
    (!t.trim().is_empty()).then_some(t)
}

fn secs(s: f64) -> String {
    if s >= 3600.0 {
        format!("{}h {:02}m", (s / 3600.0) as u64, ((s % 3600.0) / 60.0) as u64)
    } else if s >= 60.0 {
        format!("{}m {:02}s", (s / 60.0) as u64, (s % 60.0) as u64)
    } else {
        format!("{s:.1} s")
    }
}

fn ms(x: Option<f64>) -> String {
    x.map(|v| if v >= 1000.0 { format!("{:.1} s", v / 1000.0) } else if v < 10.0 { format!("{v:.1} ms") } else { format!("{v:.0} ms") }).unwrap_or_else(|| "–".into())
}

fn stat_row(o: &mut String, what: &str, s: &Option<Stats>) {
    match s {
        Some(s) => {
            let _ = write!(o, "<tr><td>{what}</td><td class=n>{}</td><td class=n>{}</td><td class=n>{}</td><td class=n>{}</td><td class=n>{}</td><td class=n>{}</td></tr>", s.n, ms(Some(s.min)), ms(Some(s.p50)), ms(Some(s.p90)), ms(Some(s.max)), ms(Some(s.mean)));
        }
        None => {
            let _ = write!(o, "<tr><td>{what}</td><td class=n>0</td><td colspan=5 class=dim>not reported</td></tr>");
        }
    }
}

/// An inline SVG line chart of one series over the run, 0..max on the y axis.
fn spark(points: &[(f64, f64)], max: f64, unit: &str, class: &str) -> String {
    let (w, h) = (640.0, 120.0);
    let t_end = points.last().map(|p| p.0).unwrap_or(1.0).max(1.0);
    let max = max.max(1.0);
    let path: Vec<String> = points.iter().map(|(t, v)| format!("{:.1},{:.1}", t / t_end * w, h - v.min(max) / max * h)).collect();
    format!(
        "<svg viewBox=\"0 0 {w} {}\" class=\"chart {class}\" role=img aria-label=\"{unit} over the run\"><line x1=0 y1={h} x2={w} y2={h} class=axis /><polyline points=\"{}\" /><text x=4 y=12>{max:.0} {unit}</text><text x=4 y={} >0</text><text x={} y={} text-anchor=end>{}</text></svg>",
        h + 16.0,
        path.join(" "),
        h - 4.0,
        w - 4.0,
        h + 14.0,
        secs(t_end)
    )
}

/// The page. `rep` is what results.json holds, `m` what measurements.json holds.
pub fn render(rep: &RunReport, m: &Measurements) -> String {
    let rs = rep.tests;
    let mut o = String::with_capacity(64 * 1024 + rs.len() * 400);
    let bad: usize = ["fail", "timeout", "infra"].iter().map(|v| rep.counts.get(*v).copied().unwrap_or(0)).sum();
    let title = format!("peermatrix run {}", m.started.replace('T', " ").trim_end_matches('Z'));
    let _ = write!(o, "<!DOCTYPE html>\n<html lang=en>\n<head>\n<meta charset=utf-8>\n<meta name=viewport content=\"width=device-width, initial-scale=1\">\n<title>{} UTC</title>\n<style>{CSS}</style>\n</head>\n<body>\n<main>\n", esc(&title));
    let _ = write!(o, "<header><h1>{} <small>UTC</small></h1><p class=lead>", esc(&title));
    if m.tests.not_run > 0 {
        let _ = write!(o, "Stopped early: {} of {} tests ran in {} on {} workers. ", m.tests.ran, rs.len(), secs(m.wall_s), m.host.workers);
    } else {
        let _ = write!(o, "{} tests in {} on {} workers. ", rs.len(), secs(m.wall_s), m.host.workers);
    }
    let flaky = rep.counts.get("flaky").copied().unwrap_or(0);
    o += &if bad == 0 { "<b class=good>Nothing is broken.</b>".to_string() } else { format!("<b class=bad>{bad} failed.</b>") };
    if flaky > 0 {
        let _ = write!(o, " {flaky} flaky.");
    }
    let _ = writeln!(o, "</p><p class=dim>{} {} · {} CPUs · peermatrix {} · run {}</p></header>", esc(&m.host.os), esc(&m.host.arch), m.host.cpus, esc(&m.host.peermatrix), esc(&m.run_id));

    // the numbers that matter at a glance
    let p = |s: &Option<Stats>, f: fn(&Stats) -> f64| ms(s.as_ref().map(f));
    let cards = [
        ("Tests run", m.tests.ran.to_string()),
        ("Passed", rep.counts.get("pass").copied().unwrap_or(0).to_string()),
        ("Failed", bad.to_string()),
        ("Wall time", secs(m.wall_s)),
        ("Tests per minute", format!("{:.1}", m.tests.tests_per_minute)),
        ("Median test", p(&m.tests.duration_ms, |s| s.p50)),
        ("p90 test", p(&m.tests.duration_ms, |s| s.p90)),
        ("Median handshake + RTT", p(&m.tests.handshake_plus_one_rtt_ms, |s| s.p50)),
    ];
    o += "<section class=cards>";
    for (k, v) in cards {
        let _ = write!(o, "<div class=card><div class=k>{k}</div><div class=v>{}</div></div>", esc(&v));
    }
    o += "</section>\n";

    // verdict bar
    let total = rs.len().max(1);
    o += "<section><div class=bar>";
    for (v, _) in VERDICTS {
        if let Some(n) = rep.counts.get(*v).filter(|n| **n > 0) {
            let _ = write!(o, "<span class=\"v-{v}\" style=\"width:{:.3}%\" title=\"{v}: {n}\"></span>", *n as f64 * 100.0 / total as f64);
        }
    }
    o += "</div><table class=legend><tbody>";
    for (v, meaning) in VERDICTS {
        if let Some(n) = rep.counts.get(*v).filter(|n| **n > 0) {
            let _ = write!(o, "<tr><td><span class=\"dot v-{v}\"></span>{v}</td><td class=n>{n}</td><td class=dim>{meaning}</td></tr>");
        }
    }
    o += "</tbody></table></section>\n";

    // needs a look
    let mut look: Vec<&TestResult> = rs.iter().filter(|t| LOOK.contains(&t.verdict.as_str())).collect();
    look.sort_by(|a, b| rank(&a.verdict).cmp(&rank(&b.verdict)).then(a.planned.test.name.cmp(&b.planned.test.name)));
    if !look.is_empty() {
        let _ = write!(o, "<section><h2>Needs a look ({})</h2>", look.len());
        for t in look.iter().take(200) {
            let a = t.attempts.iter().find(|a| a.outcome != "pass").or(t.attempts.last());
            let phase = t.failed_phase.clone().or_else(|| a.and_then(|a| a.failed_phase.clone())).unwrap_or_else(|| "–".into());
            let _ = write!(o, "<details><summary><span class=\"tag v-{}\">{}</span> {} <span class=dim>phase: {}, {} attempt{}</span></summary>", t.verdict, t.verdict, esc(&t.planned.test.name), esc(&phase), t.attempts.len(), if t.attempts.len() == 1 { "" } else { "s" });
            for (i, a) in t.attempts.iter().enumerate() {
                let _ = write!(o, "<p><b>Attempt {}</b>: {} in {}", i + 1, esc(&a.outcome), ms(Some(a.total_ms)));
                if let Some(e) = a.evidence.as_ref().or(a.note.as_ref()) {
                    let _ = write!(o, " · {}", esc(e));
                }
                o += "</p>";
                for (who, path) in [("dialer", &a.dialer_log), ("listener", &a.listener_log)] {
                    if let Some(tl) = tail(path, 30) {
                        let _ = write!(o, "<p class=dim>{who} log, last lines ({})</p><pre>{}</pre>", esc(path), esc(&tl));
                    }
                }
            }
            o += "</details>";
        }
        if look.len() > 200 {
            let _ = write!(o, "<p class=dim>…and {} more in results.json</p>", look.len() - 200);
        }
        o += "</section>\n";
    }

    // dialer x listener grid: the worst verdict of each pair across transports
    let ids: BTreeSet<&str> = rs.iter().flat_map(|t| [t.planned.test.dialer.as_str(), t.planned.test.listener.as_str()]).collect();
    if !ids.is_empty() && ids.len() <= 80 {
        let mut cell: BTreeMap<(&str, &str), Vec<&TestResult>> = BTreeMap::new();
        for t in rs {
            cell.entry((t.planned.test.dialer.as_str(), t.planned.test.listener.as_str())).or_default().push(t);
        }
        o += "<section><h2>Dialer × listener</h2><p class=dim>Each cell is the worst verdict of that pair across transports; hover for the tests.</p><div class=scroll><table class=grid><thead><tr><th>dialer ↓ listener →</th>";
        for l in &ids {
            let _ = write!(o, "<th class=rot><span>{}</span></th>", esc(l));
        }
        o += "</tr></thead><tbody>";
        for d in &ids {
            let _ = write!(o, "<tr><th>{}</th>", esc(d));
            for l in &ids {
                match cell.get(&(*d, *l)) {
                    Some(ts) => {
                        let worst = ts.iter().map(|t| t.verdict.as_str()).min_by_key(|v| rank(v)).unwrap_or("pass");
                        let tip: Vec<String> = ts.iter().map(|t| format!("{}: {}", t.verdict, t.planned.test.name)).collect();
                        let _ = write!(o, "<td class=\"v-{}\" title=\"{}\">{}</td>", esc(worst), esc(&tip.join("\n")), ts.len());
                    }
                    None => o += "<td></td>",
                }
            }
            o += "</tr>";
        }
        o += "</tbody></table></div></section>\n";
    }

    // timings
    o += "<section><h2>Timings</h2><table><thead><tr><th>Measure</th><th class=n>Tests</th><th class=n>Min</th><th class=n>p50</th><th class=n>p90</th><th class=n>Max</th><th class=n>Mean</th></tr></thead><tbody>";
    stat_row(&mut o, "Test, start to dialer exit", &m.tests.duration_ms);
    stat_row(&mut o, "Listener ready", &m.tests.listen_ms);
    stat_row(&mut o, "Handshake + one RTT (reported by the image)", &m.tests.handshake_plus_one_rtt_ms);
    stat_row(&mut o, "Ping RTT (reported by the image)", &m.tests.ping_rtt_ms);
    let _ = write!(o, "</tbody></table><p class=dim>{} attempts took {} of container time.</p>", m.tests.attempts, secs(m.tests.container_s));
    if !m.slowest.is_empty() {
        o += "<h3>Slowest tests</h3><table><thead><tr><th>Test</th><th>Verdict</th><th class=n>Time</th></tr></thead><tbody>";
        for s in &m.slowest {
            let _ = write!(o, "<tr><td>{}</td><td><span class=\"tag v-{}\">{}</span></td><td class=n>{}</td></tr>", esc(&s.name), esc(&s.verdict), esc(&s.verdict), ms(Some(s.ms)));
        }
        o += "</tbody></table>";
    }
    if !m.pairs.is_empty() {
        o += "<h3>Where the time goes, by family pair</h3><table><thead><tr><th>Pair</th><th class=n>Tests</th><th class=n>Container time</th><th class=n>Per test</th></tr></thead><tbody>";
        for p in m.pairs.iter().take(15) {
            let _ = write!(o, "<tr><td>{}</td><td class=n>{}</td><td class=n>{}</td><td class=n>{}</td></tr>", esc(&p.pair), p.tests, secs(p.seconds), secs(p.seconds / p.tests.max(1) as f64));
        }
        o += "</tbody></table>";
    }
    o += "</section>\n";

    // machine load
    if let Some(r) = &m.resources {
        let cpu: Vec<(f64, f64)> = r.samples.iter().map(|s| (s.elapsed_s, s.cpu_pct)).collect();
        let mem: Vec<(f64, f64)> = r.samples.iter().map(|s| (s.elapsed_s, s.mem_used_mb as f64)).collect();
        let _ = writeln!(
            o,
            "<section><h2>This machine during the run</h2><p>CPU: mean {:.0}%, peak {:.0}%. Memory: mean {:.0} MB, peak {} MB of {} MB. {} samples.</p><h3>CPU busy</h3>{}<h3>Memory used</h3>{}</section>",
            r.cpu_pct_mean,
            r.cpu_pct_max,
            r.mem_used_mb_mean,
            r.mem_used_mb_max,
            r.mem_total_mb,
            r.samples.len(),
            spark(&cpu, 100.0, "%", "cpu"),
            spark(&mem, r.mem_total_mb as f64, "MB", "mem")
        );
    }

    // images
    if let Some(im) = &m.images {
        let counts: Vec<String> = im.counts.iter().map(|(k, v)| format!("{v} {k}")).collect();
        let _ = write!(o, "<section><h2>Images</h2><p>{} in {}.</p><table><thead><tr><th>Image</th><th>How</th><th class=n>Time</th><th class=n>Size</th></tr></thead><tbody>", esc(&counts.join(", ")), secs(im.wall_s));
        for i in &im.images {
            let _ = write!(o, "<tr><td>{}</td><td>{}</td><td class=n>{}</td><td class=n>{}</td></tr>", esc(&i.id), esc(&i.outcome), secs(i.seconds), i.size_mb.map(|s| format!("{s:.0} MB")).unwrap_or_else(|| "–".into()));
        }
        o += "</tbody></table></section>\n";
    }

    // every test
    let mut all: Vec<&TestResult> = rs.iter().collect();
    all.sort_by(|a, b| rank(&a.verdict).cmp(&rank(&b.verdict)).then(a.planned.test.name.cmp(&b.planned.test.name)));
    let _ = write!(o, "<section><h2>Every test ({})</h2><input id=q type=search placeholder=\"Filter by name or verdict\" aria-label=\"Filter tests\"><div class=scroll><table id=all><thead><tr><th>Test</th><th>Verdict</th><th>Phase</th><th class=n>Time</th><th class=n>Handshake + RTT</th><th class=n>Attempts</th></tr></thead><tbody>", rs.len());
    for t in all {
        let last = t.attempts.last();
        let hs = t.attempts.iter().rev().find_map(|a| a.handshake_plus_one_rtt_ms);
        let _ = write!(
            o,
            "<tr><td>{}</td><td><span class=\"tag v-{}\">{}</span></td><td>{}</td><td class=n>{}</td><td class=n>{}</td><td class=n>{}</td></tr>",
            esc(&t.planned.test.name),
            esc(&t.verdict),
            esc(&t.verdict),
            esc(t.failed_phase.as_deref().unwrap_or("")),
            ms(last.map(|a| a.total_ms)),
            ms(hs),
            t.attempts.len()
        );
    }
    o += "</tbody></table></div></section>\n";
    o += "<footer class=dim>Made by peermatrix. The same run as data: results.json (every test and attempt) and measurements.json (timings and machine load).</footer>\n</main>\n";
    o += "<script>const q=document.getElementById('q'),rows=[...document.querySelectorAll('#all tbody tr')];q.addEventListener('input',()=>{const s=q.value.toLowerCase();for(const r of rows)r.hidden=s&&!r.textContent.toLowerCase().includes(s)})</script>\n</body>\n</html>\n";
    o
}

const CSS: &str = r#"
:root{--bg:#fff;--fg:#1b1f24;--dim:#5b6470;--line:#d8dee4;--panel:#f6f8fa;--pass:#2da44e;--fail:#cf222e;--timeout:#d1242f;--infra:#bc4c00;--flaky:#d4a72c;--xpass:#0969da;--known:#8250df;--unsup:#8c959f;--notrun:#d0d7de}
@media (prefers-color-scheme:dark){:root{--bg:#0d1117;--fg:#e6edf3;--dim:#8d96a0;--line:#30363d;--panel:#161b22;--notrun:#484f58}}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--fg);font:15px/1.5 system-ui,-apple-system,Segoe UI,Roboto,sans-serif}
main{max-width:1100px;margin:0 auto;padding:24px 16px 48px}h1{font-size:24px;margin:0 0 4px}h1 small{font-size:14px;color:var(--dim);font-weight:400}h2{font-size:18px;margin:32px 0 8px;border-bottom:1px solid var(--line);padding-bottom:4px}h3{font-size:15px;margin:20px 0 6px}
.lead{font-size:17px;margin:4px 0}.dim{color:var(--dim)}.good{color:var(--pass)}.bad{color:var(--fail)}
.cards{display:grid;grid-template-columns:repeat(auto-fill,minmax(150px,1fr));gap:8px;margin:20px 0}.card{background:var(--panel);border:1px solid var(--line);border-radius:6px;padding:10px 12px}.card .k{color:var(--dim);font-size:12px}.card .v{font-size:20px;font-weight:600;font-variant-numeric:tabular-nums}
.bar{display:flex;height:14px;border-radius:7px;overflow:hidden;background:var(--notrun);margin:8px 0}.bar span{display:block;height:100%}
table{border-collapse:collapse;width:100%;font-size:14px}th,td{text-align:left;padding:4px 8px;border-bottom:1px solid var(--line);vertical-align:top}th{font-weight:600}.n{text-align:right;font-variant-numeric:tabular-nums}.legend{width:auto}.legend td{border:0;padding:2px 8px}
.dot{display:inline-block;width:10px;height:10px;border-radius:50%;margin-right:6px}.tag{display:inline-block;padding:0 6px;border-radius:4px;color:#fff;font-size:12px;font-weight:600}
.v-pass{background:var(--pass)}.v-fail{background:var(--fail)}.v-timeout{background:var(--timeout)}.v-infra{background:var(--infra)}.v-flaky{background:var(--flaky)}.v-xpass{background:var(--xpass)}.v-known-fail{background:var(--known)}.v-unsupported{background:var(--unsup)}.v-not-run{background:var(--notrun);color:var(--fg)}
details{border:1px solid var(--line);border-radius:6px;padding:6px 10px;margin:6px 0;background:var(--panel)}summary{cursor:pointer}pre{background:var(--bg);border:1px solid var(--line);border-radius:4px;padding:8px;overflow:auto;font-size:12px;max-height:320px}
.scroll{overflow:auto;max-height:640px}.grid{width:auto}.grid td{width:22px;min-width:22px;text-align:center;color:#fff;font-size:11px;border:1px solid var(--bg);padding:2px}.grid th{font-size:12px;white-space:nowrap;position:sticky;left:0;background:var(--bg)}.grid thead th{position:sticky;top:0}.rot{height:140px;vertical-align:bottom}.rot span{writing-mode:vertical-rl;transform:rotate(180deg)}
.chart{width:100%;max-width:640px;height:auto;display:block}.chart polyline{fill:none;stroke-width:2}.chart.cpu polyline{stroke:var(--xpass)}.chart.mem polyline{stroke:var(--known)}.chart .axis{stroke:var(--line)}.chart text{fill:var(--dim);font-size:11px}
input[type=search]{width:100%;max-width:360px;padding:6px 8px;margin:4px 0 8px;border:1px solid var(--line);border-radius:6px;background:var(--panel);color:var(--fg);font:inherit}
footer{margin-top:40px;font-size:13px}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::results::{measurements, testdata};

    #[test]
    fn escapes_everything_that_could_be_markup() {
        assert_eq!(esc(r#"<a href="x">'&'</a>"#), "&lt;a href=&quot;x&quot;&gt;&#39;&amp;&#39;&lt;/a&gt;");
    }

    #[test]
    fn page_is_self_contained_and_puts_failures_first() {
        let rs = testdata::results();
        let rep = testdata::report(&rs);
        let m = measurements::build(&rep, true, None, vec![], 0);
        let page = render(&rep, &m);
        assert!(page.starts_with("<!DOCTYPE html>"), "{}", &page[..80]);
        assert!(page.trim_end().ends_with("</html>"));
        // nothing is fetched from anywhere
        for needle in ["src=\"http", "href=\"http", "@import", "<link"] {
            assert!(!page.contains(needle), "found {needle}");
        }
        // a test name never becomes markup
        assert!(!page.contains("<script>alert"));
        assert!(page.contains("&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt; &amp; co"));
        // the failure is listed before the table of every test
        let look = page.find("Needs a look").expect("needs-a-look section");
        let every = page.find("Every test").expect("every-test section");
        assert!(look < every);
        assert!(page.contains("dial"));
    }
}
