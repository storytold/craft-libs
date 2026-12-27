//! The syntax tree of a VBA module.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    IntDiv,
    Mod,
    Pow,
    Concat,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    Like,
    Is,
    And,
    Or,
    Xor,
    Eqv,
    Imp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    /// A number; `true` when written as an integer.
    Num(f64, bool),
    Currency(super::currency::Currency),
    Wide(i64),
    Single(f32),
    Date(f64),
    Str(String),
    Bool(bool),
    Nothing,
    Empty,
    Null,
    Name(String),
    /// `object.member`.
    Member(Box<Expr>, String),
    /// `.member` inside `With`.
    WithMember(String),
    /// `f(args)`: a call, an array index or a default member.
    Call(Box<Expr>, Vec<Arg>),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    /// `New Collection`.
    New(String),
    TypeOf(Box<Expr>, String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arg {
    /// `name:=value`.
    pub name: Option<String>,
    /// `None`: left out (`f(a, , c)`).
    pub value: Option<Expr>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VarDecl {
    pub name: String,
    /// `None`: not an array; `Some(vec![])`: a dynamic array `a()`; bounds otherwise.
    pub dims: Option<Vec<(Option<Expr>, Expr)>>,
    pub ty: Option<String>,
    pub new_object: bool,
    pub with_events: bool,
    pub fixed_len: Option<Expr>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CaseTest {
    Value(Expr),
    Range(Expr, Expr),
    Is(BinOp, Expr),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitKind {
    Sub,
    Function,
    Property,
    For,
    Do,
}

#[derive(Clone, Debug, PartialEq)]
pub enum OnError {
    ResumeNext,
    GoTo(String),
    GoToZero,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PrintItem {
    Expression(Expr),
    Space(Expr),
    Tab(Option<Expr>),
    Comma,
    Semicolon,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    FileOpen {
        path: Expr,
        number: Expr,
        mode: String,
        access: String,
        /// `Shared`, `LockRead`, `LockWrite` or `LockReadWrite` ([MS-VBAL] 5.4.5.1).
        lock: String,
        length: Option<Expr>,
    },
    FileClose(Vec<Expr>),
    FilePrint {
        number: Expr,
        items: Vec<PrintItem>,
    },
    FileWrite {
        number: Expr,
        items: Vec<PrintItem>,
    },
    FileInput {
        number: Expr,
        targets: Vec<Expr>,
    },
    FileWidth(Expr, Expr),
    FileLineInput {
        number: Expr,
        target: Expr,
    },
    FileSeek(Expr, Expr),
    /// Inclusive one-based bytes (Binary) or records (Random); None means the whole file.
    FileLock {
        unlock: bool,
        number: Expr,
        range: Option<(Expr, Option<Expr>)>,
    },
    FileTransfer {
        write: bool,
        number: Expr,
        position: Option<Expr>,
        target: Expr,
    },
    Dim(Vec<VarDecl>),
    Static(Vec<VarDecl>),
    ReDim {
        preserve: bool,
        vars: Vec<ArrayRedim>,
    },
    Const(Vec<(String, Expr)>),
    /// `target = value`, or `Set target = value`.
    Assign {
        target: Expr,
        value: Expr,
        set: bool,
    },
    AlignSet {
        right: bool,
        target: Expr,
        value: Expr,
    },
    /// A call statement: `Foo a, b`, `Call Foo(a, b)`, `obj.Method a`.
    Call(Expr, Vec<Arg>),
    RaiseEvent(String, Vec<Arg>),
    If {
        branches: Vec<(Expr, Vec<Line>)>,
        otherwise: Option<Vec<Line>>,
    },
    Select {
        expr: Expr,
        cases: Vec<(Vec<CaseTest>, Vec<Line>)>,
        otherwise: Option<Vec<Line>>,
    },
    For {
        var: Expr,
        from: Expr,
        to: Expr,
        step: Option<Expr>,
        body: Vec<Line>,
    },
    ForEach {
        var: Expr,
        collection: Expr,
        body: Vec<Line>,
    },
    /// `Do [While|Until c] … Loop [While|Until c]`: (until, condition).
    Do {
        pre: Option<(bool, Expr)>,
        post: Option<(bool, Expr)>,
        body: Vec<Line>,
    },
    While {
        cond: Expr,
        body: Vec<Line>,
    },
    Exit(ExitKind),
    With {
        object: Expr,
        body: Vec<Line>,
    },
    OnError(OnError),
    GoTo(String),
    GoSub(String),
    OnBranch {
        selector: Expr,
        labels: Vec<String>,
        gosub: bool,
    },
    Return,
    Label(String),
    /// Retry the statement whose error is being handled.
    Resume,
    /// `Resume Next`.
    ResumeNext,
    /// `Resume label`: leaves the error handler for the label.
    ResumeLabel(String),
    /// `Erase a`.
    Erase(Vec<String>),
    /// `Debug.Print a; b`.
    Print(Vec<Expr>),
    /// `Stop`: break in a debug session; otherwise stop the macro.
    Stop,
    /// `End`: stops the macro.
    End,
}

/// A statement and the line it starts on.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub line: u32,
    pub stmt: Stmt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcKind {
    Sub,
    Function,
    PropertyGet,
    PropertyLet,
    PropertySet,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: String,
    pub by_val: bool,
    pub array: bool,
    pub optional: bool,
    pub default: Option<Expr>,
    pub param_array: bool,
    pub ty: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Proc {
    pub is_static: bool,
    pub name: String,
    pub kind: ProcKind,
    pub params: Vec<Param>,
    pub body: Vec<Line>,
    pub public: bool,
    pub ret_ty: Option<String>,
    pub line: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecordDecl {
    pub name: String,
    pub public: bool,
    pub fields: Vec<VarDecl>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModuleAst {
    pub type_declarations: std::collections::BTreeMap<(String, String), String>,
    pub default_types: std::collections::BTreeMap<char, String>,
    pub const_types: std::collections::BTreeMap<String, String>,
    pub exposed: bool,
    pub name: String,
    pub default_member: Option<String>,
    pub option_explicit: bool,
    pub option_base: i64,
    pub compare_text: bool,
    /// Module-level variables: (declaration, public).
    pub vars: Vec<(VarDecl, bool)>,
    pub consts: Vec<(String, Expr, bool)>,
    pub procs: Vec<Proc>,
    pub records: Vec<RecordDecl>,
    pub enums: Vec<(String, bool, Vec<String>)>,
    pub implements: Vec<String>,
    pub events: Vec<(String, Vec<Param>)>,
    pub declares: Vec<NativeDecl>,
}

/// Parsed native metadata never selects an unchecked DLL or ABI.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeDecl {
    pub name: String,
    pub library: String,
    pub alias: String,
    pub public: bool,
    pub ptr_safe: bool,
    pub function: bool,
    pub params: Vec<Param>,
    pub ret_ty: Option<String>,
}

/// A declared array name and its optional lower and required upper bounds.
pub type ArrayRedim = (String, Vec<(Option<Expr>, Expr)>);
