//! The declarations in a file (ARCH-4, NAVIGA-6), read from its syntax tree in the languages
//! below, and by its lines in others (`navigate::outline_lines`).

use std::ops::Range;
use std::path::Path;

use tree_sitter::{Language, Node, Parser};

use crate::diff::{Diff, Row};
use crate::language::language_for;
use crate::navigate::{Symbol, outline_lines};

/// The largest text parsed; a larger one is read by its lines.
const LARGEST: usize = 2 << 20;

/// The declarations in `text`, the file at `path`, by line. Prose and a file in no known
/// language have none: a line starting with a word such as "type" declares nothing there.
pub fn outline(path: &Path, text: &str) -> Vec<Symbol> {
    match language_for(path, text) {
        None | Some("markdown") => Vec::new(),
        Some(language) => parsed(language, text).unwrap_or_else(|| outline_lines(text)),
    }
}

/// The declarations of the new version of the file at `path` (the old one's when it is deleted),
/// each with the rows of `diff` it takes: from its name's to its last line's.
pub fn in_diff(path: &Path, diff: &Diff) -> Vec<(Range<usize>, Symbol)> {
    let added = (diff.rows.iter()).any(|row| !matches!(row, Row::Removed { .. }));
    let rows: Vec<usize> = (0..diff.rows.len())
        .filter(|&row| !added || !matches!(diff.rows[row], Row::Removed { .. }))
        .collect();
    let lines: Vec<&str> = (rows.iter())
        .map(|&row| &diff.text[diff.spans[row].clone()])
        .collect();
    (outline(path, &lines.join("\n")).into_iter())
        .filter_map(|symbol| {
            let last = rows.get(symbol.end).or(rows.last())?;
            Some((*rows.get(symbol.line)?..last + 1, symbol))
        })
        .collect()
}

/// Whether the file at `path` is read from its syntax tree, by its name alone.
pub(crate) fn parses(path: &Path) -> bool {
    language_for(path, "").is_some_and(|language| grammar(language).is_some())
}

/// Whether what the file at `path` declares is always after a keyword on its line, as
/// `navigate` finds without parsing.
pub(crate) fn by_keyword(path: &Path) -> bool {
    matches!(language_for(path, ""), Some("rust" | "python"))
}

/// A language's grammar, and the kinds of its nodes that declare something with the word shown
/// for each.
type Grammar = (Language, &'static [(&'static str, &'static str)]);

fn grammar(language: &str) -> Option<Grammar> {
    Some(match language {
        "rust" => (
            tree_sitter_rust::LANGUAGE.into(),
            &[
                ("function_item", "fn"),
                ("function_signature_item", "fn"),
                ("struct_item", "struct"),
                ("enum_item", "enum"),
                ("union_item", "union"),
                ("trait_item", "trait"),
                ("type_item", "type"),
                ("associated_type", "type"),
                ("mod_item", "mod"),
                ("const_item", "const"),
                ("static_item", "static"),
                ("macro_definition", "macro_rules!"),
                ("impl_item", "impl"),
            ],
        ),
        "python" => (
            tree_sitter_python::LANGUAGE.into(),
            &[
                ("class_definition", "class"),
                ("function_definition", "def"),
            ],
        ),
        "javascript" => (tree_sitter_javascript::LANGUAGE.into(), SCRIPT),
        "typescript" => (tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(), SCRIPT),
        "tsx" => (tree_sitter_typescript::LANGUAGE_TSX.into(), SCRIPT),
        "go" => (
            tree_sitter_go::LANGUAGE.into(),
            &[
                ("function_declaration", "func"),
                ("method_declaration", "func"),
                ("type_spec", "type"),
                ("type_alias", "type"),
                ("const_spec", "const"),
            ],
        ),
        "c" => (tree_sitter_c::LANGUAGE.into(), C),
        "cpp" => (tree_sitter_cpp::LANGUAGE.into(), C),
        "csharp" => (
            tree_sitter_c_sharp::LANGUAGE.into(),
            &[
                ("namespace_declaration", "namespace"),
                ("file_scoped_namespace_declaration", "namespace"),
                ("class_declaration", "class"),
                ("struct_declaration", "struct"),
                ("interface_declaration", "interface"),
                ("enum_declaration", "enum"),
                ("record_declaration", "record"),
                ("delegate_declaration", "delegate"),
                ("method_declaration", "method"),
                ("constructor_declaration", "constructor"),
                ("property_declaration", "property"),
            ],
        ),
        "java" => (
            tree_sitter_java::LANGUAGE.into(),
            &[
                ("class_declaration", "class"),
                ("interface_declaration", "interface"),
                ("annotation_type_declaration", "@interface"),
                ("enum_declaration", "enum"),
                ("record_declaration", "record"),
                ("method_declaration", "method"),
                ("constructor_declaration", "constructor"),
            ],
        ),
        "kotlin" => (
            tree_sitter_kotlin_sg::LANGUAGE.into(),
            &[
                ("class_declaration", "class"),
                ("object_declaration", "object"),
                ("function_declaration", "fun"),
                ("type_alias", "typealias"),
            ],
        ),
        "scala" => (
            tree_sitter_scala::LANGUAGE.into(),
            &[
                ("class_definition", "class"),
                ("object_definition", "object"),
                ("trait_definition", "trait"),
                ("enum_definition", "enum"),
                ("function_definition", "def"),
                ("function_declaration", "def"),
                ("type_definition", "type"),
            ],
        ),
        "swift" => (
            tree_sitter_swift::LANGUAGE.into(),
            &[
                ("class_declaration", "class"),
                ("protocol_declaration", "protocol"),
                ("function_declaration", "func"),
                ("protocol_function_declaration", "func"),
                ("init_declaration", "init"),
                ("typealias_declaration", "typealias"),
            ],
        ),
        "ruby" => (
            tree_sitter_ruby::LANGUAGE.into(),
            &[
                ("class", "class"),
                ("module", "module"),
                ("method", "def"),
                ("singleton_method", "def"),
            ],
        ),
        "php" => (
            tree_sitter_php::LANGUAGE_PHP.into(),
            &[
                ("namespace_definition", "namespace"),
                ("class_declaration", "class"),
                ("interface_declaration", "interface"),
                ("trait_declaration", "trait"),
                ("enum_declaration", "enum"),
                ("function_definition", "function"),
                ("method_declaration", "function"),
            ],
        ),
        "lua" => (
            tree_sitter_lua::LANGUAGE.into(),
            &[("function_declaration", "function")],
        ),
        "bash" => (
            tree_sitter_bash::LANGUAGE.into(),
            &[("function_definition", "function")],
        ),
        _ => return None,
    })
}

/// JavaScript's and TypeScript's.
const SCRIPT: &[(&str, &str)] = &[
    ("function_declaration", "function"),
    ("generator_function_declaration", "function"),
    ("function_signature", "function"),
    ("class_declaration", "class"),
    ("abstract_class_declaration", "class"),
    ("method_definition", "method"),
    ("abstract_method_signature", "method"),
    ("field_definition", "method"),
    ("public_field_definition", "method"),
    ("interface_declaration", "interface"),
    ("type_alias_declaration", "type"),
    ("enum_declaration", "enum"),
    ("internal_module", "namespace"),
    ("module", "namespace"),
    ("variable_declarator", "const"),
];

/// C's and C++'s.
const C: &[(&str, &str)] = &[
    ("function_definition", "function"),
    ("struct_specifier", "struct"),
    ("union_specifier", "union"),
    ("enum_specifier", "enum"),
    ("class_specifier", "class"),
    ("namespace_definition", "namespace"),
    ("concept_definition", "concept"),
    ("alias_declaration", "using"),
    ("type_definition", "typedef"),
    ("preproc_def", "define"),
    ("preproc_function_def", "define"),
];

/// The declarations in the syntax tree of `text`; `None` in a language with no grammar here,
/// and for a text too large to parse.
fn parsed(language: &str, text: &str) -> Option<Vec<Symbol>> {
    let (grammar, kinds) = grammar(language).filter(|_| text.len() <= LARGEST)?;
    let mut parser = Parser::new();
    parser.set_language(&grammar).ok()?;
    let tree = parser.parse(text, None)?;
    let mut symbols: Vec<Symbol> = Vec::new();
    // How deep in the tree the declarations around the node are. The tree is walked without
    // recursion: a long expression is as deep as it is long.
    let mut open: Vec<usize> = Vec::new();
    let mut cursor = tree.walk();
    // Counted here: the cursor counts it anew each time it is asked.
    let mut level = 0;
    loop {
        let node = cursor.node();
        while open.last().is_some_and(|&around| around >= level) {
            open.pop();
        }
        let kind = (kinds.iter()).find(|(of, _)| node.is_named() && *of == node.kind());
        let declared = kind.and_then(|&(_, kind)| declared(node, kind, text));
        if let Some((kind, at, name)) = declared.filter(|(_, _, name)| !name.is_empty()) {
            let start = at.start_position();
            let line = &text[at.start_byte() - start.column..at.start_byte()];
            symbols.push(Symbol {
                line: start.row,
                column: line.chars().count(),
                end: last_line(node),
                kind,
                name,
                depth: open.len(),
            });
            open.push(level);
        }
        if cursor.goto_first_child() {
            level += 1;
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return Some(symbols);
            }
            level -= 1;
        }
    }
}

/// The line `node` ends on: the one before when it ends with a line break, as C's `#define`.
fn last_line(node: Node) -> usize {
    let (start, end) = (node.start_position().row, node.end_position());
    match end.column {
        0 => end.row.saturating_sub(1).max(start),
        _ => end.row,
    }
}

/// What `node`, of a kind that declares a `kind`, declares: the word shown for it, the node of
/// its name, and the name. `None` when it only refers to something (C's `struct a b;`), or is a
/// local.
fn declared<'t>(
    node: Node<'t>,
    kind: &'static str,
    text: &str,
) -> Option<(&'static str, Node<'t>, String)> {
    let field = |name| node.child_by_field_name(name);
    let of = |node: Node| {
        let words: Vec<&str> = text[node.byte_range()].split_whitespace().collect();
        words.join(" ")
    };
    let mut kind = kind;
    let at = match node.kind() {
        "impl_item" => {
            let of_type = field("type")?;
            return Some(match field("trait") {
                Some(of_trait) => {
                    // From the `!` of `impl !Send for T`.
                    let name = format!("{} for {}", of(of_trait), of(of_type));
                    (kind, of_trait, name)
                }
                None => (kind, of_type, of(of_type)),
            });
        }
        "variable_declarator" => {
            let function = field("value").is_some_and(|value| is_function(value));
            if function {
                kind = "function";
            } else if !is_constant(node, text) {
                return None;
            }
            field("name").filter(|name| name.kind() == "identifier")?
        }
        "field_definition" | "public_field_definition" => {
            field("value").filter(|value| is_function(*value))?;
            field("name").or(field("property"))?
        }
        "struct_specifier" | "union_specifier" | "enum_specifier" | "class_specifier" => {
            field("body")?;
            field("name")?
        }
        // C++'s names of functions and C's typedefs are inside what they declare: `*f(int)`.
        "function_definition" | "type_definition" if field("name").is_none() => {
            let mut at = field("declarator")?;
            while let Some(inner) = (at.child_by_field_name("declarator"))
                .or_else(|| at.named_child(0).filter(|_| wraps_name(at)))
            {
                at = inner;
            }
            at
        }
        "class_declaration" if field("declaration_kind").is_some() => {
            kind = match of(field("declaration_kind")?).as_str() {
                "struct" => "struct",
                "enum" => "enum",
                "extension" => "extension",
                "actor" => "actor",
                _ => "class",
            };
            field("name")?
        }
        _ => match field("name") {
            Some(name) => name,
            // Kotlin's has no fields.
            None => {
                let mut cursor = node.walk();
                let mut names = node.named_children(&mut cursor);
                names.find(|n| matches!(n.kind(), "simple_identifier" | "type_identifier"))?
            }
        },
    };
    Some((kind, at, of(at)))
}

/// Whether `node`, part of a C declarator, holds the name with no field for it: `(f)`, `&f`.
fn wraps_name(node: Node) -> bool {
    matches!(
        node.kind(),
        "parenthesized_declarator" | "reference_declarator" | "attributed_declarator"
    )
}

fn is_function(value: Node) -> bool {
    matches!(
        value.kind(),
        "arrow_function" | "function_expression" | "generator_function"
    )
}

/// Whether JavaScript's `node`, a name declared with its value, is a constant of the file.
fn is_constant(node: Node, text: &str) -> bool {
    let Some(declaration) = node.parent() else {
        return false;
    };
    let outer = declaration.parent().map(|outer| outer.kind());
    let keyword = declaration.child(0).map(|word| &text[word.byte_range()]);
    keyword == Some("const") && matches!(outer, Some("program" | "export_statement"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each declaration as `LINE-END:COLUMN KIND NAME`, indented by its depth.
    fn listed(path: &str, text: &str) -> Vec<String> {
        assert!(parses(Path::new(path)), "{path}");
        let symbols = outline(Path::new(path), text);
        (symbols.into_iter())
            .map(|s| {
                let indent = "  ".repeat(s.depth);
                format!(
                    "{indent}{}-{}:{} {} {}",
                    s.line, s.end, s.column, s.kind, s.name
                )
            })
            .collect()
    }

    #[test]
    fn rust_declarations_are_read_from_the_tree() {
        let text = "\
//! fn not_this
#[derive(Debug)]
pub(crate) struct Token<T> {
    kind: T,
}
impl<T: fmt::Debug> fmt::Display
    for Token<T>
{
    const A: &str = \"fn nor_this() {}\";
    /* é */ fn new() -> Self {
        let local = || 1;
        fn inner() {}
    }
}
macro_rules! twice { () => {} }
trait Run { type Out; fn run(&self); }
fn broken( {
";
        assert_eq!(
            listed("a.rs", text),
            [
                "2-4:18 struct Token",
                "5-13:20 impl fmt::Display for Token<T>",
                "  8-8:10 const A",
                "  9-12:15 fn new",
                "    11-11:11 fn inner",
                "14-14:13 macro_rules! twice",
                "15-15:6 trait Run",
                "  15-15:17 type Out",
                "  15-15:25 fn run",
            ]
        );
    }

    #[test]
    fn scripts_list_methods_and_functions_held_in_names() {
        let text = "\
import x from 'y';
export const LIMIT = 3, { a } = x;
let count = 0;
export default async function render() { const local = 1; const inner = () => 1; }
export const Page = ({ a }: Props) => {
  return a;
};
class Shape extends Base {
  #size = 1;
  constructor() { super(); }
  area = () => 1;
  get size() { return 1; }
}
interface Props { a: string }
type Id = string;
enum Color { Red }
namespace N { export function f() {} }
";
        let want = [
            "1-1:13 const LIMIT",
            "3-3:30 function render",
            "  3-3:64 function inner",
            "4-6:13 function Page",
            "7-12:6 class Shape",
            "  9-9:2 method constructor",
            "  10-10:2 method area",
            "  11-11:6 method size",
            "13-13:10 interface Props",
            "14-14:5 type Id",
            "15-15:5 enum Color",
            "16-16:10 namespace N",
            "  16-16:30 function f",
        ];
        assert_eq!(listed("a.ts", text), want);
        assert_eq!(listed("a.tsx", text), want);
        assert_eq!(
            listed("a.js", "function* gen() {}\nclass A { b = () => 1 }\n"),
            ["0-0:10 function gen", "1-1:6 class A", "  1-1:10 method b"]
        );
    }

    #[test]
    fn c_names_are_found_inside_what_they_declare() {
        let text = "\
#define MAX 10
static int *helper(void);
static int *
helper(void) {
  struct node n;
  return 0;
}
typedef struct node { int a; } node_t;
enum color { RED };
";
        assert_eq!(
            listed("a.c", text),
            [
                "0-0:8 define MAX",
                "3-6:0 function helper",
                "7-7:31 typedef node_t",
                "  7-7:15 struct node",
                "8-8:5 enum color",
            ]
        );
        let text = "\
namespace a::b {
template <typename T> class Box : Base {
 public:
  ~Box() {}
  T &get() { return x; }
  int later();
};
int Box::later() { return 1; }
using Id = int;
}
";
        assert_eq!(
            listed("a.cpp", text),
            [
                "0-9:10 namespace a::b",
                "  1-6:28 class Box",
                "    3-3:2 function ~Box",
                "    4-4:5 function get",
                "  7-7:4 function Box::later",
                "  8-8:6 using Id",
            ]
        );
    }

    #[test]
    fn other_languages_list_theirs() {
        let cases: &[(&str, &str, &[&str])] = &[
            (
                "a.py",
                "@wraps\nclass Shape(Base):\n    async def area(self):\n        pass\n\nx = 1\n",
                &["1-3:6 class Shape", "  2-3:14 def area"],
            ),
            (
                "a.go",
                "package a\nfunc (r *Repo) Read() {}\nfunc main() {}\ntype (\n\tA struct{}\n\tB = A\n)\nconst (\n\tX = iota\n\tY\n)\n",
                &[
                    "1-1:15 func Read",
                    "2-2:5 func main",
                    "4-4:1 type A",
                    "5-5:1 type B",
                    "8-8:1 const X",
                    "9-9:1 const Y",
                ],
            ),
            (
                "a.cs",
                "namespace N {\n  class A {\n    public A() {}\n    int Run<T>(int x) => 1;\n    int Size { get; }\n  }\n  record R(int X);\n}\n",
                &[
                    "0-7:10 namespace N",
                    "  1-5:8 class A",
                    "    2-2:11 constructor A",
                    "    3-3:8 method Run",
                    "    4-4:8 property Size",
                    "  6-6:9 record R",
                ],
            ),
            (
                "A.java",
                "@X\npublic class A {\n  A() {}\n  @Override\n  public int run() { return 1; }\n  enum E { P }\n}\n",
                &[
                    "1-6:13 class A",
                    "  2-2:2 constructor A",
                    "  4-4:13 method run",
                    "  5-5:7 enum E",
                ],
            ),
            (
                "a.kt",
                "data class A(val x: Int) {\n  fun run() = 1\n}\nobject B\nfun String.shout() = this\n",
                &[
                    "0-2:11 class A",
                    "  1-1:6 fun run",
                    "3-3:7 object B",
                    "4-4:11 fun shout",
                ],
            ),
            (
                "a.scala",
                "object A {\n  def run(x: Int): Int = x\n}\ncase class B(x: Int)\ntrait C\n",
                &[
                    "0-2:7 object A",
                    "  1-1:6 def run",
                    "3-3:11 class B",
                    "4-4:6 trait C",
                ],
            ),
            (
                "a.swift",
                "struct A {\n  init() {}\n  func run() {}\n}\nextension A {}\nprotocol P { func go() }\n",
                &[
                    "0-3:7 struct A",
                    "  1-1:2 init init",
                    "  2-2:7 func run",
                    "4-4:10 extension A",
                    "5-5:9 protocol P",
                    "  5-5:18 func go",
                ],
            ),
            (
                "a.rb",
                "module M\n  class A < B\n    def run; end\n    def self.make\n    end\n  end\nend\n",
                &[
                    "0-6:7 module M",
                    "  1-5:8 class A",
                    "    2-2:8 def run",
                    "    3-4:13 def make",
                ],
            ),
            (
                "a.php",
                "<p>class no</p>\n<?php\nclass A {\n  public function run() {}\n}\nfunction f() {}\n",
                &["2-4:6 class A", "  3-3:18 function run", "5-5:9 function f"],
            ),
            (
                "a.lua",
                "local function f() end\nfunction M.g()\nend\n",
                &["0-0:15 function f", "1-2:9 function M.g"],
            ),
            (
                "a.sh",
                "run() {\n  echo\n}\nfunction go { :; }\n",
                &["0-2:0 function run", "3-3:9 function go"],
            ),
        ];
        for (path, text, want) in cases {
            assert_eq!(listed(path, text), *want, "{path}");
        }
    }

    #[test]
    fn a_language_with_no_grammar_here_is_read_by_its_lines() {
        let zig = Path::new("a.zig");
        assert!(!parses(zig));
        let names = |path: &str, text: &str| -> Vec<String> {
            let symbols = outline(Path::new(path), text);
            symbols.into_iter().map(|s| s.name).collect()
        };
        assert_eq!(names("a.zig", "pub fn main() void {}\n"), ["main"]);
        assert!(names("a.md", "type of thing\n").is_empty());
        assert!(names("a.txt", "type of thing\n").is_empty());
        // Too large to parse.
        let large = format!("fn a() {{}}\n{}", " ".repeat(LARGEST));
        assert_eq!(names("a.rs", &large), ["a"]);
        // As deep as it is long.
        let deep = format!("const A: u32 = {}1;\nfn b() {{}}\n", "1 + ".repeat(50_000));
        assert_eq!(names("a.rs", &deep), ["A", "b"]);
    }

    #[test]
    fn declarations_of_a_diff_are_its_new_versions_by_row() {
        let old = "fn a() {\n    one();\n    two();\n}\n\nfn gone() {}\n";
        let new = "fn a() {\n    1;\n    two();\n}\n\nfn b() {}\n";
        let rows = |old, new| {
            let found = in_diff(Path::new("a.rs"), &Diff::lines(old, new));
            let named = found.into_iter().map(|(rows, symbol)| (rows, symbol.name));
            named.collect::<Vec<_>>()
        };
        // Line 2 is removed and added: two rows of `a`. The row of `gone` is not `b`'s.
        assert_eq!(rows(old, new), [(0..5, "a".into()), (7..8, "b".into())]);
        // A deleted file has its old version's.
        assert_eq!(rows(old, ""), [(0..4, "a".into()), (5..6, "gone".into())]);
        assert!(rows("", "").is_empty());
    }
}
