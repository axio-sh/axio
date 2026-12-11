use super::*;
use std::fmt::Write as _;

/// The text with every token that is not plain written `«K:text»`.
fn marked(lang: Lang, src: &str) -> String {
    let tokens = highlight(lang, src);
    check_cover(src, &tokens);
    let mut out = String::new();
    for (range, kind) in tokens {
        let text = &src[range];
        match code(kind) {
            None => out.push_str(text),
            Some(c) => write!(out, "«{c}:{text}»").unwrap(),
        }
    }
    out
}

fn code(kind: Kind) -> Option<&'static str> {
    Some(match kind {
        Kind::Plain => return None,
        Kind::Keyword => "K",
        Kind::Type => "T",
        Kind::Function => "F",
        Kind::String => "S",
        Kind::Number => "N",
        Kind::Comment => "C",
        Kind::Operator => "O",
        Kind::Punctuation => "P",
        Kind::Constant => "V",
        Kind::Attribute => "A",
        Kind::Tag => "G",
        Kind::DiffAdd => "+",
        Kind::DiffRemove => "-",
        Kind::DiffHunk => "H",
    })
}

/// The ranges cover the text in order, on char boundaries, none empty, no
/// two neighbours of one kind.
fn check_cover(src: &str, tokens: &[Token]) {
    let mut at = 0;
    let mut last = None;
    for (range, kind) in tokens {
        assert_eq!(range.start, at, "gap or overlap at {at}");
        assert!(range.start < range.end, "empty range at {at}");
        assert!(src.is_char_boundary(range.start) && src.is_char_boundary(range.end));
        assert_ne!(last, Some(*kind), "two {kind:?} runs side by side at {at}");
        last = Some(*kind);
        at = range.end;
    }
    assert_eq!(at, src.len(), "the tokens stop short");
}

/// Each row is a source line and how it should come back.
fn golden(lang: Lang, rows: &[(&str, &str)]) {
    let src: Vec<&str> = rows.iter().map(|r| r.0).collect();
    let src = src.join("\n");
    let got = marked(lang, &src);
    for (n, (row, got)) in rows.iter().zip(got.split('\n')).enumerate() {
        assert_eq!(got, row.1, "{lang:?} line {}: {:?}", n + 1, row.0);
    }
    by_lines_matches_whole(lang, &src);
}

/// Lexing line by line with the carried state gives what lexing the whole
/// text does.
fn by_lines_matches_whole(lang: Lang, src: &str) {
    let mut state = LineState::default();
    let mut joined = Vec::new();
    let mut off = 0;
    for line in src.split('\n') {
        let (tokens, next) = highlight_line(lang, &state, line);
        check_cover(line, &tokens);
        joined.extend(
            tokens
                .into_iter()
                .map(|(r, k)| (r.start + off..r.end + off, k)),
        );
        state = next;
        off += line.len() + 1;
    }
    assert_eq!(
        per_byte(&joined, src.len()),
        per_byte(&highlight(lang, src), src.len())
    );
}

fn per_byte(tokens: &[Token], len: usize) -> Vec<Kind> {
    let mut kinds = vec![Kind::Plain; len];
    for (range, kind) in tokens {
        kinds[range.clone()].fill(*kind);
    }
    kinds
}

#[test]
fn rust() {
    golden(
        Lang::Rust,
        &[
            (
                "/* outer /* inner */ still */ fn main() {",
                "«C:/* outer /* inner */ still */» «K:fn» «F:main»«P:()» «P:{»",
            ),
            (
                r##"    let s = r#"a "quoted" b"#;"##,
                r##"    «K:let» s «O:=» «S:r#"a "quoted" b"#»«P:;»"##,
            ),
            (r"    let c = '\'';", r"    «K:let» c «O:=» «S:'\''»«P:;»"),
            (
                "    let x: Vec<u8> = vec![1, 2];",
                "    «K:let» x«P::» «T:Vec»«O:<»«T:u8»«O:>» «O:=» «F:vec!»«P:[»«N:1»«P:,» «N:2»«P:];»",
            ),
            ("    #[derive(Debug)]", "    «A:#[derive(Debug)]»"),
            (
                "    'outer: loop { break 'outer; }",
                "    «T:'outer»«P::» «K:loop» «P:{» «K:break» «T:'outer»«P:;» «P:}»",
            ),
            (r#"    let m = "two"#, r#"    «K:let» m «O:=» «S:"two»"#),
            (
                r#"lines" + 1.5e-3f64;"#,
                r#"«S:lines"» «O:+» «N:1.5e-3f64»«P:;»"#,
            ),
            ("}", "«P:}»"),
        ],
    );
}

#[test]
fn rust_nested_comment_spans_lines() {
    golden(
        Lang::Rust,
        &[
            ("/* a /* b", "«C:/* a /* b»"),
            ("*/ still */ x", "«C:*/ still */» x"),
        ],
    );
}

#[test]
fn javascript() {
    golden(
        Lang::JavaScript,
        &[
            (
                r"const re = /a\/b[/]/g; // c",
                r"«K:const» re «O:=» «S:/a\/b[/]/g»«P:;» «C:// c»",
            ),
            (
                "let t = `x ${a + `in ${b}`} y`;",
                "«K:let» t «O:=» «S:`x »«P:${»a «O:+» «S:`in »«P:${»b«P:}»«S:`»«P:}»«S: y`»«P:;»",
            ),
            (
                r#"const el = <div className="x">Don't {name}</div>;"#,
                r#"«K:const» el «O:=» «P:<»«G:div» «A:className»«O:=»«S:"x"»«P:>»Don't «P:{»name«P:}</»«G:div»«P:>;»"#,
            ),
            (
                "if (a < b) { f(a / 2); }",
                "«K:if» «P:(»a «O:<» b«P:)» «P:{» «F:f»«P:(»a «O:/» «N:2»«P:);» «P:}»",
            ),
            ("let u = `open ${", "«K:let» u «O:=» «S:`open »«P:${»"),
            ("  x } close`", "  x «P:}»«S: close`»"),
        ],
    );
}

#[test]
fn jsx_spans_lines() {
    golden(
        Lang::JavaScript,
        &[
            ("return (", "«K:return» «P:(»"),
            ("  <ul>", "  «P:<»«G:ul»«P:>»"),
            (
                "    <li key={id}>It's {n}</li>",
                "    «P:<»«G:li» «A:key»«O:=»«P:{»id«P:}>»It's «P:{»n«P:}</»«G:li»«P:>»",
            ),
            ("  </ul>", "  «P:</»«G:ul»«P:>»"),
            (");", "«P:);»"),
        ],
    );
}

#[test]
fn python() {
    golden(
        Lang::Python,
        &[
            ("@dataclass", "«A:@dataclass»"),
            ("class Point:", "«K:class» «T:Point»«P::»"),
            (
                r#"    """Doc with 'quotes'"#,
                r#"    «S:"""Doc with 'quotes'»"#,
            ),
            (
                r#"    and "more" lines.""""#,
                r#"«S:    and "more" lines."""»"#,
            ),
            (
                "    def norm(self, x: int) -> float:",
                "    «K:def» «F:norm»«P:(»self«P:,» x«P::» «T:int»«P:)» «O:->» «T:float»«P::»",
            ),
            (
                r#"        return f"{x}" if x else None  # done"#,
                r#"        «K:return» «S:f"{x}"» «K:if» x «K:else» «V:None»  «C:# done»"#,
            ),
            (
                r"    r = rb'\'' + '''",
                r"    r «O:=» «S:rb'\''» «O:+» «S:'''»",
            ),
            ("x'''", "«S:x'''»"),
        ],
    );
}

#[test]
fn go() {
    golden(
        Lang::Go,
        &[
            (
                "func (r *T) Name() string {",
                "«K:func» «P:(»r «O:*»T«P:)» «F:Name»«P:()» «T:string» «P:{»",
            ),
            ("\ts := `raw", "\ts «O::=» «S:`raw»"),
            ("line`", "«S:line`»"),
            (
                r#"	return fmt.Sprintf("%d\n", 'x', nil)"#,
                r#"	«K:return» fmt«P:.»«F:Sprintf»«P:(»«S:"%d\n"»«P:,» «S:'x'»«P:,» «V:nil»«P:)»"#,
            ),
            ("}", "«P:}»"),
        ],
    );
}

#[test]
fn c_and_cpp() {
    golden(
        Lang::C,
        &[
            ("#include <stdio.h>", "«A:#include» «S:<stdio.h>»"),
            ("#define MAX 10", "«A:#define» «V:MAX» «N:10»"),
            ("/* multi", "«C:/* multi»"),
            (
                "   line */ int main(void) {",
                "«C:   line */» «T:int» «F:main»«P:(»«T:void»«P:)» «P:{»",
            ),
            (
                r#"    const char *s = R"x(a)" b)x";"#,
                r#"    «K:const» «T:char» «O:*»s «O:=» «S:R"x(a)" b)x"»«P:;»"#,
            ),
            ("    return MAX;", "    «K:return» «V:MAX»«P:;»"),
            ("}", "«P:}»"),
        ],
    );
}

#[test]
fn swift() {
    golden(
        Lang::Swift,
        &[
            (
                "@MainActor func greet(_ name: String) -> String {",
                "«A:@MainActor» «K:func» «F:greet»«P:(»_ name«P::» «T:String»«P:)» «O:->» «T:String» «P:{»",
            ),
            (
                r##"    let raw = #"a "b" c"#"##,
                r##"    «K:let» raw «O:=» «S:#"a "b" c"#»"##,
            ),
            (r#"    return """"#, r#"    «K:return» «S:"""»"#),
            (r"    Hi \(name)", r"«S:    Hi \(name)»"),
            (
                r#"    """ /* a /* b */ c */"#,
                r#"«S:    """» «C:/* a /* b */ c */»"#,
            ),
            ("}", "«P:}»"),
        ],
    );
}

#[test]
fn kotlin() {
    golden(
        Lang::Kotlin,
        &[
            (
                "data class User(val name: String) {",
                "«K:data» «K:class» «T:User»«P:(»«K:val» name«P::» «T:String»«P:)» «P:{»",
            ),
            (
                r#"    fun hello() = """Hi ${name}"#,
                r#"    «K:fun» «F:hello»«P:()» «O:=» «S:"""Hi ${name}»"#,
            ),
            (r#"""" + 'c'"#, r#"«S:"""» «O:+» «S:'c'»"#),
            ("}", "«P:}»"),
        ],
    );
}

#[test]
fn shell() {
    golden(
        Lang::Shell,
        &[
            ("#!/bin/bash", "«C:#!/bin/bash»"),
            ("for f in *.txt; do", "«K:for» f «K:in» *.txt«O:;» «K:do»"),
            (
                r#"  echo "name: $(basename "$f" .txt) ${HOME}" 'it''s' # note"#,
                r#"  «F:echo» «S:"name: »«P:$(»«F:basename» «S:"»«V:$f»«S:"» .txt«P:)»«S: »«V:${HOME}»«S:"» «S:'it''s'» «C:# note»"#,
            ),
            ("done", "«K:done»"),
            (
                "cat <<-'EOF' | grep x",
                "«F:cat» «O:<<-»«V:'EOF'» «O:|» «F:grep» x",
            ),
            ("\t$not expanded", "«S:\t$not expanded»"),
            ("\tEOF", "\t«V:EOF»"),
            (
                "X=1 make -j4 2>&1",
                "«V:X»«O:=»1 «F:make» -j4 «N:2»«O:>&»«N:1»",
            ),
            ("echo 'multi", "«F:echo» «S:'multi»"),
            ("line' a#b", "«S:line'» a#b"),
            ("cat <<EOF", "«F:cat» «O:<<»«V:EOF»"),
            ("home $HOME", "«S:home »«V:$HOME»"),
            ("EOF", "«V:EOF»"),
        ],
    );
}

#[test]
fn zsh_substitution_spans_lines() {
    golden(
        Lang::Shell,
        &[
            ("x=$(git log |", "«V:x»«O:=»«P:$(»«F:git» log «O:|»"),
            ("  head -1)", "  «F:head» -1«P:)»"),
            (
                "print -r -- ${(j:,:)arr}",
                "«F:print» -r -- «V:${(j:,:)arr}»",
            ),
        ],
    );
}

#[test]
fn shell_case_patterns() {
    golden(
        Lang::Shell,
        &[
            (r#"case "$1" in"#, r#"«K:case» «S:"»«V:$1»«S:"» «K:in»"#),
            (
                "  -h|--help) usage; exit 0 ;;",
                "  -h«O:|»--help«P:)» «F:usage»«O:;» «F:exit» «N:0» «O:;;»",
            ),
            (
                "  *) (cd x && ls) ;;",
                "  *«P:)» «P:(»«F:cd» x «O:&&» «F:ls»«P:)» «O:;;»",
            ),
            ("esac", "«K:esac»"),
            (
                "[[ -n $x ]] && echo y",
                "«K:[[» -n «V:$x» «K:]]» «O:&&» «F:echo» y",
            ),
        ],
    );
}

#[test]
fn console() {
    golden(
        Lang::Console,
        &[
            (r#"$ ls -la "my dir""#, r#"«P:$» «F:ls» -la «S:"my dir"»"#),
            ("total 0 # not a comment", "total 0 # not a comment"),
            (r"% echo $HOME \", r"«P:%» «F:echo» «V:$HOME» \"),
            ("> done", "«P:>» done"),
            ("~/src$ cargo test", "«P:~/src$» «F:cargo» test"),
        ],
    );
}

#[test]
fn json() {
    golden(
        Lang::Json,
        &[
            (
                r#"{"key": "va\"l\\ue", "n": -1.5e3, "ok": [true, null],"#,
                r#"«P:{»«A:"key"»«P::» «S:"va\"l\\ue"»«P:,» «A:"n"»«P::» «N:-1.5e3»«P:,» «A:"ok"»«P::» «P:[»«V:true»«P:,» «V:null»«P:],»"#,
            ),
            (" // comment", " «C:// comment»"),
            (r#" "u": "\u00e9"}"#, r#" «A:"u"»«P::» «S:"\u00e9"»«P:}»"#),
        ],
    );
}

#[test]
fn toml() {
    golden(
        Lang::Toml,
        &[
            ("[package]", "«P:[»«T:package»«P:]»"),
            (
                r#"name = "axio" # the name"#,
                r#"«A:name» «O:=» «S:"axio"» «C:# the name»"#,
            ),
            ("deps = [", "«A:deps» «O:=» «P:[»"),
            (r#"  "serde","#, r#"  «S:"serde"»«P:,»"#),
            ("]", "«P:]»"),
            (
                "when = 1979-05-27T07:32:00Z",
                "«A:when» «O:=» «N:1979-05-27T07:32:00Z»",
            ),
            ("text = '''", "«A:text» «O:=» «S:'''»"),
            (r"raw \n'''", r"«S:raw \n'''»"),
            (
                r#"t = { a.b = true, "c" = inf }"#,
                r#"«A:t» «O:=» «P:{» «A:a.b» «O:=» «V:true»«P:,» «A:"c"» «O:=» «V:inf» «P:}»"#,
            ),
            ("[[bin]]", "«P:[[»«T:bin»«P:]]»"),
        ],
    );
}

#[test]
fn yaml() {
    golden(
        Lang::Yaml,
        &[
            ("# config", "«C:# config»"),
            ("name: axio", "«A:name»«P::» «S:axio»"),
            ("on:", "«A:on»«P::»"),
            (
                "  push: { branches: [main] }",
                "  «A:push»«P::» «P:{» «A:branches»«P::» «P:[»«S:main»«P:]» «P:}»",
            ),
            ("steps:", "«A:steps»«P::»"),
            ("  - run: |", "  «P:-» «A:run»«P::» «P:|»"),
            (r#"      echo "hi""#, r#"«S:      echo "hi"»"#),
            ("", ""),
            ("      # not a comment", "«S:      # not a comment»"),
            (
                "    shell: bash # yes",
                "    «A:shell»«P::» «S:bash» «C:# yes»",
            ),
            (
                "  - &anchor 'x': 1.5",
                "  «P:-» «V:&anchor» «A:'x'»«P::» «N:1.5»",
            ),
            ("    on: true", "    «A:on»«P::» «V:true»"),
            ("...", "«P:...»"),
        ],
    );
}

#[test]
fn markdown_with_fences() {
    golden(
        Lang::Markdown,
        &[
            ("# Title", "«K:# Title»"),
            (
                "Some `code` and [a link](http://x.y).",
                "Some «S:`code`» and «P:[»a link«P:](»«S:http://x.y»«P:)».",
            ),
            ("- item", "«P:-» item"),
            ("> quote", "«P:>» quote"),
            ("```rust", "«P:```»«A:rust»"),
            ("fn x() {} /* open", "«K:fn» «F:x»«P:()» «P:{}» «C:/* open»"),
            ("```", "«P:```»"),
            (
                "*/ after `a`` b` and ``` inline",
                "*/ after «S:`a`` b`» and ``` inline",
            ),
            ("  ~~~", "  «P:~~~»"),
            ("x `y`", "x `y`"),
        ],
    );
}

#[test]
fn diff() {
    golden(
        Lang::Diff,
        &[
            ("diff --git a/x b/x", "«K:diff --git a/x b/x»"),
            ("--- a/x", "«K:--- a/x»"),
            ("+++ b/x", "«K:+++ b/x»"),
            ("@@ -1,3 +1,3 @@ fn main", "«H:@@ -1,3 +1,3 @@ fn main»"),
            (" keep", " keep"),
            ("--- removed line", "«-:--- removed line»"),
            ("+added", "«+:+added»"),
            (" keep", " keep"),
            (
                r"\ No newline at end of file",
                r"«C:\ No newline at end of file»",
            ),
            ("-trailing", "«-:-trailing»"),
        ],
    );
}

#[test]
fn html() {
    golden(
        Lang::Html,
        &[
            ("<!DOCTYPE html>", "«K:<!DOCTYPE html>»"),
            ("<!-- a", "«C:<!-- a»"),
            (
                r#" comment --><p class="x">Hi &amp; bye</p>"#,
                r#"«C: comment -->»«P:<»«G:p» «A:class»«O:=»«S:"x"»«P:>»Hi «V:&amp;» bye«P:</»«G:p»«P:>»"#,
            ),
            (
                "<script>let a = 1;</script>",
                "«P:<»«G:script»«P:>»«K:let» a «O:=» «N:1»«P:;</»«G:script»«P:>»",
            ),
            (
                "<style>p { color: red; }</style>",
                "«P:<»«G:style»«P:>»«G:p» «P:{» «A:color»«P::» red«P:;» «P:}</»«G:style»«P:>»",
            ),
            ("<script>", "«P:<»«G:script»«P:>»"),
            ("/* x", "«C:/* x»"),
            ("</script>", "«P:</»«G:script»«P:>»"),
        ],
    );
}

#[test]
fn css() {
    golden(
        Lang::Css,
        &[
            (
                "@media (max-width: 600px) {",
                "«K:@media» «P:(»«A:max-width»«P::» «N:600px»«P:)» «P:{»",
            ),
            (
                "  .card > a:hover, #main { color: #fff !important; width: calc(100% - 2em); }",
                "  «T:.card» «O:>» «G:a»«K::hover»«P:,» «T:#main» «P:{» «A:color»«P::» «N:#fff» «K:!important»«P:;» «A:width»«P::» «F:calc»«P:(»«N:100%» «O:-» «N:2em»«P:);» «P:}»",
            ),
            ("  margin: 0;", "  «A:margin»«P::» «N:0»«P:;»"),
            ("}", "«P:}»"),
            ("/* done */", "«C:/* done */»"),
        ],
    );
}

#[test]
fn unknown_languages_are_plain() {
    assert_eq!(Lang::from_fence("brainfuck"), Lang::Plain);
    assert_eq!(marked(Lang::Plain, "fn main() {}"), "fn main() {}");
    assert!(highlight(Lang::Plain, "").is_empty());
}

#[test]
fn fence_aliases() {
    let cases = [
        ("rs", Lang::Rust),
        ("rust,ignore", Lang::Rust),
        ("{.rust}", Lang::Rust),
        ("ts", Lang::JavaScript),
        ("tsx", Lang::JavaScript),
        ("JS", Lang::JavaScript),
        ("py", Lang::Python),
        ("sh", Lang::Shell),
        ("zsh", Lang::Shell),
        ("bash title=\"x\"", Lang::Shell),
        ("console", Lang::Console),
        ("yml", Lang::Yaml),
        ("toml", Lang::Toml),
        ("jsonc", Lang::Json),
        ("md", Lang::Markdown),
        ("patch", Lang::Diff),
        ("html", Lang::Html),
        ("scss", Lang::Css),
        ("c++", Lang::C),
        ("hpp", Lang::C),
        ("kt", Lang::Kotlin),
        ("swift", Lang::Swift),
        ("golang", Lang::Go),
        ("", Lang::Plain),
    ];
    for (info, lang) in cases {
        assert_eq!(Lang::from_fence(info), lang, "{info:?}");
    }
    assert_eq!(Lang::from_path("src/main.rs"), Lang::Rust);
    assert_eq!(Lang::from_path("/home/a/.zshrc"), Lang::Shell);
    assert_eq!(Lang::from_path("Makefile"), Lang::Plain);
    assert_eq!(Lang::from_path(".gitignore"), Lang::Plain);
}

const ALL: [Lang; 17] = [
    Lang::Plain,
    Lang::Rust,
    Lang::JavaScript,
    Lang::Python,
    Lang::Go,
    Lang::Shell,
    Lang::Console,
    Lang::Json,
    Lang::Toml,
    Lang::Yaml,
    Lang::Markdown,
    Lang::Diff,
    Lang::Html,
    Lang::Css,
    Lang::C,
    Lang::Swift,
    Lang::Kotlin,
];

/// A fixed xorshift, so the "random" inputs are the same on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// Characters that open and close things in some language.
const NASTY: &[&str] = &[
    "\"",
    "'",
    "`",
    "\\",
    "/",
    "*",
    "#",
    "$",
    "(",
    ")",
    "{",
    "}",
    "[",
    "]",
    "<",
    ">",
    "!",
    "-",
    "+",
    "@",
    "=",
    ":",
    ";",
    ",",
    ".",
    "|",
    "&",
    "%",
    "~",
    "\n",
    "\r",
    "\t",
    " ",
    "\0",
    "r",
    "x",
    "EOF",
    "<<",
    "\"\"\"",
    "'''",
    "```",
    "${",
    "$(",
    "/*",
    "*/",
    "<!--",
    "-->",
    "<script>",
    "</script>",
    "<style>",
    "@@ -1 +1 @@",
    "\n+",
    "\n-",
    "\n ",
    "é",
    "€",
    "😀",
    "r#\"",
];

fn nasty(rng: &mut Rng, len: usize) -> String {
    let mut s = String::new();
    while s.len() < len {
        s.push_str(NASTY[(rng.next() % NASTY.len() as u64) as usize]);
    }
    s
}

#[test]
fn random_bytes_never_break_the_cover() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for round in 0..64 {
        let bytes: Vec<u8> = (0..512).map(|_| rng.next() as u8).collect();
        let lossy = String::from_utf8_lossy(&bytes).into_owned();
        let soup = nasty(&mut rng, 2048);
        for lang in ALL {
            for src in [&lossy, &soup] {
                let tokens = highlight(lang, src);
                check_cover(src, &tokens);
                if round % 8 == 0 {
                    by_lines_matches_whole(lang, src);
                }
            }
        }
    }
}

#[test]
fn line_api_takes_anything() {
    let mut rng = Rng(7);
    for lang in ALL {
        let mut state = LineState::default();
        for _ in 0..200 {
            let line = nasty(&mut rng, 64);
            let (tokens, next) = highlight_line(lang, &state, &line);
            check_cover(&line, &tokens);
            state = next;
        }
    }
}

#[test]
fn long_lines_are_plain_past_the_cap() {
    let mut rng = Rng(42);
    let line = nasty(&mut rng, 3 * LINE_CAP).replace(['\n', '\r'], " ");
    let src = format!("{line}\nfn x() {{}}");
    for lang in ALL {
        let tokens = highlight(lang, &src);
        check_cover(&src, &tokens);
        for (range, kind) in &tokens {
            let past_cap = range.end > LINE_CAP && range.start < line.len();
            assert!(
                !past_cap || *kind == Kind::Plain,
                "{lang:?} coloured past the line cap"
            );
        }
    }
    // A token that runs over the cap is cut at it.
    let long = format!("// {}", "x".repeat(LINE_CAP * 2));
    let tokens = highlight(Lang::Rust, &long);
    assert_eq!(
        tokens,
        vec![
            (0..LINE_CAP, Kind::Comment),
            (LINE_CAP..long.len(), Kind::Plain)
        ]
    );
}

#[test]
fn input_past_the_cap_is_plain() {
    let src = "let x = 1;\n".repeat(INPUT_CAP / 11 + 1000);
    let tokens = highlight(Lang::Rust, &src);
    check_cover(&src, &tokens);
    let (last, kind) = tokens.last().unwrap();
    assert_eq!(*kind, Kind::Plain);
    assert!(last.start <= INPUT_CAP && last.end == src.len());
}

/// 1 MiB of each language, of its fixture and of noise, costs a bounded
/// number of steps per byte.
#[test]
fn throughput_is_linear() {
    let mut rng = Rng(3);
    let fixtures: &[(Lang, &str)] = &[
        (Lang::Plain, "plain text\n"),
        (
            Lang::Rust,
            "/* a /* b */ */ fn main() { let s = r#\"x\"#; let c = 'c'; vec![1]; } // x\n",
        ),
        (
            Lang::JavaScript,
            "const a = `x ${b} y` / 2; let r = /a[/]b/g; <div a=\"b\">t {x}</div>;\n",
        ),
        (
            Lang::Python,
            "def f(x):\n    return f'{x}' + \"\"\"doc\n\"\"\" # c\n",
        ),
        (Lang::Go, "func f() { s := `a\nb`; return \"x\\n\" }\n"),
        (
            Lang::Shell,
            "echo \"$(date \"+%s\") ${HOME}\" 'x' | grep a # c\ncat <<EOF\nx $y\nEOF\n",
        ),
        (Lang::Console, "$ ls -la\noutput line\n"),
        (Lang::Json, "{\"a\": [1, -2.5e3, true, null, \"x\\\"y\"]}\n"),
        (Lang::Toml, "[a]\nb = \"c\"\nd = [\n 1,\n]\ne = '''\nx'''\n"),
        (Lang::Yaml, "a:\n  - b: |\n      text\n    c: 'd'\n"),
        (
            Lang::Markdown,
            "# h\ntext `code` [l](u)\n```rust\nfn x() {}\n```\n",
        ),
        (Lang::Diff, "--- a\n+++ b\n@@ -1,2 +1,2 @@\n-a\n+b\n c\n"),
        (
            Lang::Html,
            "<p class=\"a\">x &amp; y</p><!-- c -->\n<script>let a = 1;</script>\n",
        ),
        (
            Lang::Css,
            "a > b:hover { color: #fff; width: calc(1px + 2em); }\n",
        ),
        (
            Lang::C,
            "#include <x.h>\nint main(void) { return R\"d(x)d\"[0]; } /* c */\n",
        ),
        (
            Lang::Swift,
            "func f() -> String { #\"a\"# + \"\"\"\nb\n\"\"\" }\n",
        ),
        (Lang::Kotlin, "fun f() = \"\"\"a\nb\"\"\" + 'c' // x\n"),
    ];
    let mut inputs: Vec<(Lang, String)> = Vec::new();
    for (lang, fixture) in fixtures {
        inputs.push((*lang, fixture.repeat(INPUT_CAP / fixture.len())));
        inputs.push((*lang, nasty(&mut rng, INPUT_CAP)));
        // One huge line of openers that never close.
        for opener in ["/", "`", "'", "\"", "<", "{", "$(", "[", "#", "-"] {
            inputs.push((*lang, opener.repeat(INPUT_CAP / opener.len())));
        }
        // Backtick runs of every length up to the inline-code limit.
        let runs: String = (1..=16).map(|n| "`".repeat(n) + " x ").collect();
        inputs.push((*lang, runs.repeat(INPUT_CAP / runs.len())));
    }
    for (lang, src) in &inputs {
        let (tokens, steps) = run(*lang, src);
        check_cover(src, &tokens);
        let budget = 16 * src.len() as u64 + 1024;
        assert!(
            steps <= budget,
            "{lang:?}: {steps} steps for {} bytes",
            src.len()
        );
    }
}
