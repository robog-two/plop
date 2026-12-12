//! Random documents and edits against the tag rules: visible text is never lost
//! or changed by an edit, normalize is idempotent, and offsets stay valid.

use plop_app::tags::*;

struct R(u64);
impl R { fn n(&mut self, m: usize) -> usize { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; (self.0 % m as u64) as usize } }

const WF: &[&str] = &["<Bold>", "</Bold>", "<Italic>", "</Italic>", "<H1>", "</H1>", "<Color value=\"rgb(1,2,3)\">", "</Color>", "<Bubble>", "</Bubble>", "<Foo x=\"1\">", "</Foo>", "&lt;", "&amp;", "a", "b", "é", "e\u{301}", "漢", "😀", "👨‍👩‍👧", "\n", "\n", " ", "\n\n"];
const BAD: &[&str] = &["<", ">", "&", "<Bold", "&lt", "</", "<>", "< b>", "</Bold x>", "<Bold<Italic>", "&nbsp;", "<1>"];
const TYPED: &[&str] = &["a", "<", "&", ">", "&lt;", "<Bold>", "é", "e\u{301}", "😀", "漢字", "\n", "", "x</Bold>", "&amp;"];

fn gen(r: &mut R, bad: bool) -> String {
    let mut s = String::new();
    for _ in 0..r.n(14) {
        if bad && r.n(3) == 0 { s.push_str(BAD[r.n(BAD.len())]); } else { s.push_str(WF[r.n(WF.len())]); }
    }
    s
}

fn check(doc: &Doc, ctx: &str) {
    let mut v = 0; let mut rw = 0;
    for a in &doc.atoms {
        assert!(doc.raw.is_char_boundary(a.raw.start) && doc.raw.is_char_boundary(a.raw.end), "{ctx}");
        assert!(doc.vis.is_char_boundary(a.vis.start) && doc.vis.is_char_boundary(a.vis.end), "{ctx}");
        assert_eq!(a.vis.start, v, "{ctx}"); assert!(a.raw.start >= rw, "{ctx}");
        v = a.vis.end; rw = a.raw.end;
    }
    assert_eq!(v, doc.vis.len(), "{ctx}");
    for i in 0..=doc.vis.len() { if doc.vis.is_char_boundary(i) {
        let r = doc.vis_to_raw_insert(i);
        assert!(doc.raw.is_char_boundary(r), "{ctx} insert {i}");
    }}
    for i in 0..=doc.raw.len() { if doc.raw.is_char_boundary(i) {
        let v = doc.raw_to_vis(i); assert!(doc.vis.is_char_boundary(v), "{ctx}");
    }}
    let _ = doc.paragraphs(); let _ = doc.runs(0..doc.vis.len());
    let _ = doc.runs_with_mark(0..doc.vis.len(), Some(&(0..doc.vis.len().min(1))));
}

fn depth_ok(raw: &str) -> bool {
    for line in raw.split('\n') {
        let mut st: Vec<String> = vec![];
        let mut i = 0;
        // use the parser's view via normalize idempotence instead
        let _ = (&mut st, &mut i, line);
    }
    normalize(raw) == raw
}

#[test]
fn fuzz() {
    let mut r = R(0x9e3779b97f4a7c15);
    let mut fails: Vec<String> = vec![];
    for it in 0..1500 {
        let bad = it % 2 == 1;
        let raw = gen(&mut r, bad);
        let ctx = format!("{}raw={raw:?}", if bad {"BAD "} else {"WF "});
        let d = parse(&raw);
        check(&d, &ctx);
        let n = normalize(&raw);
        if normalize(&n) != n { fails.push(format!("normalize not idempotent {ctx} -> {n:?}")); }
        let nv = parse(&n).vis;
        if nv != d.vis { fails.push(format!("normalize changed visible text {ctx} {:?} -> {:?}", d.vis, nv)); }
        let _ = parse_revealed(&raw);
        // escape roundtrip
        let t = TYPED[r.n(TYPED.len())];
        if parse(&escape(t)).vis != t { fails.push(format!("escape roundtrip {t:?}")); }
        // edits on the normalized doc
        let doc = parse(&n);
        if doc.vis.is_empty() && TYPED[0].is_empty() {}
        let bounds: Vec<usize> = (0..=doc.vis.len()).filter(|i| doc.vis.is_char_boundary(*i)).collect();
        let a = bounds[r.n(bounds.len())]; let b = bounds[r.n(bounds.len())];
        let (a, b) = (a.min(b), a.max(b));
        let text = TYPED[r.n(TYPED.len())];
        let out = std::panic::catch_unwind(|| doc.replace(a..b, text));
        let out = match out { Ok(o) => o, Err(_) => { fails.push(format!("PANIC replace {ctx} norm={n:?} {a}..{b} {text:?}")); continue } };
        let expect = format!("{}{}{}", &doc.vis[..a], text, &doc.vis[b..]);
        let nd = parse(&out);
        check(&nd, &format!("after edit {ctx}"));
        if nd.vis != expect { fails.push(format!("EDIT mismatch {ctx} norm={n:?} {a}..{b} {text:?}: got {:?} want {:?} raw={out:?}", nd.vis, expect)); }
        if !depth_ok(&out) { fails.push(format!("edit left unnormalized raw {out:?}")); }
    }
    fails.sort(); fails.dedup();
    assert!(fails.is_empty(), "{} failures, first ones: {:#?}", fails.len(), &fails[..fails.len().min(20)]);
}
