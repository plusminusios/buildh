//! Интерпретатор подмножества Python для плагинов exteraGram.
//!
//! Значения однопоточные (`Rc`), поэтому весь код плагинов выполняется
//! в выделенном потоке `PluginHost`. Каждый вызов ограничен бюджетом
//! шагов — плагин не может зациклить приложение.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::rc::Rc;

use super::py_parse::{BinOp, CmpOp, Expr, Module, Param, PyFStrPart, Stmt, UnOp, parse_module};
use super::sdk::{self, Native, SdkCtx};

/// Бюджет шагов на один вызов из плагина (защита от бесконечных циклов).
pub const CALL_BUDGET: u64 = 4_000_000;

// ---------------------------------------------------------------------------
// Значения
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub enum Value {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(Rc<str>),
    List(Rc<RefCell<Vec<Value>>>),
    Tuple(Rc<Vec<Value>>),
    /// Словарь с сохранением порядка ключей.
    Dict(Rc<RefCell<Vec<(Value, Value)>>>),
    /// Нативные объекты SDK (params, HookResult, строки настроек, logger).
    Native(Rc<RefCell<Native>>),
    /// Класс, объявленный плагином, либо встроенный (BasePlugin, исключения).
    Class(Rc<PyClass>),
    /// Экземпляр класса плагина.
    Instance(Rc<PyInstance>),
    /// Функция, объявленная в плагине.
    Function(Rc<PyFunction>),
    /// Метод экземпляра: связан с `obj`.
    Bound {
        obj: Rc<PyInstance>,
        name: String,
    },
    /// Метод значения: str.startswith, list.append, logger.info...
    Method {
        obj: Box<Value>,
        name: String,
    },
}

pub struct PyClass {
    pub name: String,
    pub bases: Vec<Rc<PyClass>>,
    pub methods: HashMap<String, Rc<PyFunction>>,
    /// Класс наследует BasePlugin — экземплярам доступны нативные методы.
    pub plugin_base: bool,
    /// Встроенное исключение (Exception, ValueError, ...).
    pub exception: bool,
}

pub struct PyInstance {
    pub class: Rc<PyClass>,
    pub attrs: RefCell<HashMap<String, Value>>,
}

pub struct PyFunction {
    pub name: String,
    pub params: Vec<Param>,
    pub body: Rc<Vec<Stmt>>,
}

/// Управляющий поток исполнения операторов.
pub enum Ctrl {
    /// Значение последнего выражения не важно.
    Fallthrough,
    Return(Value),
    Break,
    Continue,
    Exc(PyException),
}

/// Исключение времени выполнения.
#[derive(Clone, Debug)]
pub struct PyException {
    pub class: String,
    pub message: String,
    /// True, если это ошибка «API не поддерживается на iOS».
    pub unsupported: bool,
}

impl PyException {
    pub fn new(class: &str, message: impl Into<String>) -> Self {
        Self {
            class: class.to_owned(),
            message: message.into(),
            unsupported: false,
        }
    }

    pub fn unsupported_api(message: impl Into<String>) -> Self {
        Self {
            class: "RustgramUnsupportedApi".to_owned(),
            message: message.into(),
            unsupported: true,
        }
    }
}

impl Value {
    pub fn str(s: impl Into<String>) -> Value {
        Value::Str(Rc::from(s.into().as_str()))
    }

    pub fn truthy(&self) -> bool {
        match self {
            Value::None => false,
            Value::Bool(b) => *b,
            Value::Int(i) => *i != 0,
            Value::Float(f) => *f != 0.0,
            Value::Str(s) => !s.is_empty(),
            Value::List(l) => !l.borrow().is_empty(),
            Value::Tuple(t) => !t.is_empty(),
            Value::Dict(d) => !d.borrow().is_empty(),
            Value::Native(n) => !matches!(&*n.borrow(), Native::None),
            Value::Class(_)
            | Value::Instance(_)
            | Value::Function(_)
            | Value::Bound { .. }
            | Value::Method { .. } => true,
        }
    }

    /// Имя типа для сообщений об ошибках.
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::None => "NoneType",
            Value::Bool(_) => "bool",
            Value::Int(_) => "int",
            Value::Float(_) => "float",
            Value::Str(_) => "str",
            Value::List(_) => "list",
            Value::Tuple(_) => "tuple",
            Value::Dict(_) => "dict",
            Value::Native(n) => match &*n.borrow() {
                Native::None => "NoneType",
                _ => "object",
            },
            Value::Class(_) => "type",
            Value::Instance(_) => "instance",
            Value::Function(_) | Value::Bound { .. } | Value::Method { .. } => "function",
        }
    }

    pub fn repr(&self) -> String {
        match self {
            Value::None => "None".to_owned(),
            Value::Bool(b) => b.to_string(),
            Value::Int(i) => i.to_string(),
            Value::Float(f) => {
                if f.fract() == 0.0 && f.is_finite() {
                    format!("{f:.1}")
                } else {
                    format!("{f}")
                }
            }
            Value::Str(s) => format!("'{s}'"),
            Value::List(l) => {
                let items: Vec<String> = l.borrow().iter().map(plain).collect();
                format!("[{}]", items.join(", "))
            }
            Value::Tuple(t) => {
                let items: Vec<String> = t.iter().map(plain).collect();
                format!("({})", items.join(", "))
            }
            Value::Dict(d) => {
                let items: Vec<String> = d
                    .borrow()
                    .iter()
                    .map(|(k, v)| format!("{}: {}", plain(k), plain(v)))
                    .collect();
                format!("{{{}}}", items.join(", "))
            }
            Value::Native(n) => sdk::native_repr(&n.borrow()),
            Value::Class(c) => format!("<class '{}'>", c.name),
            Value::Instance(_) => "<plugin object>".to_owned(),
            Value::Function(f) => format!("<function {}>", f.name),
            Value::Bound { name, .. } | Value::Method { name, .. } => {
                format!("<bound method {name}>")
            }
        }
    }

    pub fn to_string_value(&self) -> Result<String, PyException> {
        Ok(match self {
            Value::Str(s) => s.to_string(),
            Value::None => "None".to_owned(),
            Value::Bool(b) => b.to_string(),
            Value::Int(i) => i.to_string(),
            Value::Float(f) => {
                if f.fract() == 0.0 && f.is_finite() {
                    format!("{f:.1}")
                } else {
                    format!("{f}")
                }
            }
            Value::List(l) => {
                let items: Vec<String> = l
                    .borrow()
                    .iter()
                    .map(|v| v.to_string_value())
                    .collect::<Result<_, _>>()?;
                format!("[{}]", items.join(", "))
            }
            Value::Tuple(t) => {
                let items: Vec<String> = t
                    .iter()
                    .map(|v| v.to_string_value())
                    .collect::<Result<_, _>>()?;
                format!("({})", items.join(", "))
            }
            Value::Dict(d) => {
                let items: Vec<String> = d
                    .borrow()
                    .iter()
                    .map(|(k, v)| {
                        Ok(format!(
                            "{}: {}",
                            k.to_string_value()?,
                            v.to_string_value()?
                        ))
                    })
                    .collect::<Result<Vec<_>, PyException>>()?;
                format!("{{{}}}", items.join(", "))
            }
            Value::Native(n) => sdk::native_to_string(&n.borrow())?,
            Value::Instance(i) => {
                if let Some(Value::Str(s)) = i.attrs.borrow().get("__str_hint__").cloned() {
                    s.to_string()
                } else {
                    "<plugin object>".to_owned()
                }
            }
            Value::Class(c) => format!("<class '{}'>", c.name),
            Value::Function(f) => format!("<function {}>", f.name),
            Value::Bound { name, .. } | Value::Method { name, .. } => {
                format!("<bound method {name}>")
            }
        })
    }
}

fn plain(v: &Value) -> String {
    match v {
        Value::Str(s) => format!("'{s}'"),
        other => other.repr(),
    }
}

// ---------------------------------------------------------------------------
// Интерпретатор
// ---------------------------------------------------------------------------

pub struct Interp {
    pub globals: Rc<RefCell<HashMap<String, Value>>>,
    /// Контекст SDK текущего плагина (настройки, хуки, меню, лог).
    pub sdk: Rc<RefCell<SdkCtx>>,
    pub steps: u64,
    pub budget: u64,
}

impl Interp {
    pub fn new(sdk: Rc<RefCell<SdkCtx>>) -> Self {
        Self {
            globals: Rc::new(RefCell::new(HashMap::new())),
            sdk,
            steps: 0,
            budget: CALL_BUDGET,
        }
    }

    fn tick(&mut self) -> Result<(), PyException> {
        self.steps += 1;
        if self.steps > self.budget {
            return Err(PyException::new(
                "RuntimeError",
                "превышен бюджет выполнения плагина (возможно, бесконечный цикл)",
            ));
        }
        Ok(())
    }

    /// Исполняет модуль плагина верхнего уровня.
    pub fn exec_module(&mut self, module: &Module) -> Result<(), PyException> {
        self.exec_stmts(&module.body).map(|_| ())
    }

    fn exec_stmts(&mut self, stmts: &[Stmt]) -> Result<Ctrl, PyException> {
        for stmt in stmts {
            match self.exec_stmt(stmt)? {
                Ctrl::Fallthrough => {}
                other => return Ok(other),
            }
        }
        Ok(Ctrl::Fallthrough)
    }

    fn exec_stmt(&mut self, stmt: &Stmt) -> Result<Ctrl, PyException> {
        self.tick()?;
        match stmt {
            Stmt::Pass => Ok(Ctrl::Fallthrough),
            Stmt::Expr(e) => {
                self.eval(e)?;
                Ok(Ctrl::Fallthrough)
            }
            Stmt::Assign { targets, value } => {
                let value = self.eval(value)?;
                for target in targets {
                    self.assign(target, &value)?;
                }
                Ok(Ctrl::Fallthrough)
            }
            Stmt::AugAssign { target, op, value } => {
                let current = self.eval(target)?;
                let rhs = self.eval(value)?;
                let result = self.binop(*op, &current, &rhs)?;
                self.assign(target, &result)?;
                Ok(Ctrl::Fallthrough)
            }
            Stmt::If { branches, orelse } => {
                for (test, body) in branches {
                    if self.eval(test)?.truthy() {
                        return self.exec_stmts(body);
                    }
                }
                self.exec_stmts(orelse)
            }
            Stmt::While { test, body } => {
                loop {
                    self.tick()?;
                    if !self.eval(test)?.truthy() {
                        break;
                    }
                    match self.exec_stmts(body)? {
                        Ctrl::Break => break,
                        Ctrl::Return(v) => return Ok(Ctrl::Return(v)),
                        Ctrl::Exc(e) => return Ok(Ctrl::Exc(e)),
                        _ => {}
                    }
                }
                Ok(Ctrl::Fallthrough)
            }
            Stmt::For { target, iter, body } => {
                let iterable = self.eval(iter)?;
                let items = self.iterate(&iterable)?;
                for item in items {
                    self.assign(target, &item)?;
                    match self.exec_stmts(body)? {
                        Ctrl::Break => break,
                        Ctrl::Return(v) => return Ok(Ctrl::Return(v)),
                        Ctrl::Exc(e) => return Ok(Ctrl::Exc(e)),
                        _ => {}
                    }
                }
                Ok(Ctrl::Fallthrough)
            }
            Stmt::FuncDef { name, params, body } => {
                let func = Rc::new(PyFunction {
                    name: name.clone(),
                    params: params.clone(),
                    body: Rc::new(body.clone()),
                });
                self.globals
                    .borrow_mut()
                    .insert(name.clone(), Value::Function(func));
                Ok(Ctrl::Fallthrough)
            }
            Stmt::ClassDef { name, bases, body } => {
                self.define_class(name, bases, body)?;
                Ok(Ctrl::Fallthrough)
            }
            Stmt::Return(value) => {
                let value = match value {
                    Some(e) => self.eval(e)?,
                    None => Value::None,
                };
                Ok(Ctrl::Return(value))
            }
            Stmt::Break => Ok(Ctrl::Break),
            Stmt::Continue => Ok(Ctrl::Continue),
            Stmt::Raise(value) => {
                let value = match value {
                    Some(e) => self.eval(e)?,
                    None => {
                        return Ok(Ctrl::Exc(PyException::new(
                            "RuntimeError",
                            "исключение без сообщения",
                        )));
                    }
                };
                Err(self.raise_value(&value))
            }
            Stmt::Import(names) => {
                for (path, alias) in names {
                    let module = sdk::load_module(self, path)?;
                    let bind = alias
                        .clone()
                        .unwrap_or_else(|| path.rsplit('.').next().unwrap_or(path).to_owned());
                    self.globals.borrow_mut().insert(bind, module);
                }
                Ok(Ctrl::Fallthrough)
            }
            Stmt::ImportFrom {
                module,
                names,
                star,
            } => {
                let module_value = sdk::load_module(self, module)?;
                let exports = sdk::module_exports(self, module, &module_value)?;
                if *star {
                    let mut globals = self.globals.borrow_mut();
                    for (name, value) in exports {
                        globals.insert(name, value);
                    }
                } else {
                    for (name, alias) in names {
                        let value = exports
                            .iter()
                            .find(|(n, _)| n == name)
                            .map(|(_, v)| v.clone())
                            .ok_or_else(|| {
                                PyException::new(
                                    "ImportError",
                                    format!("в модуле {module} нет имени {name}"),
                                )
                            })?;
                        let bind = alias.clone().unwrap_or_else(|| name.clone());
                        self.globals.borrow_mut().insert(bind, value);
                    }
                }
                Ok(Ctrl::Fallthrough)
            }
            Stmt::Global(names) | Stmt::Nonlocal(names) => {
                // В нашей модели локальных областей видимости, кроме вызовов
                // функций, нет; имена уже живут в globals. Декларация — no-op.
                let _ = names;
                Ok(Ctrl::Fallthrough)
            }
            Stmt::Try {
                body,
                handlers,
                orelse,
                finally,
            } => {
                // Исключения из eval приходят как Err — нормализуем в Ctrl::Exc.
                let result = match self.exec_stmts(body) {
                    Ok(inner) => inner,
                    Err(e) => Ctrl::Exc(e),
                };
                let mut outcome = match result {
                    Ctrl::Exc(e) => {
                        let mut handled: Option<Ctrl> = None;
                        for handler in handlers {
                            if self.exception_matches(&e, &handler.class)? {
                                if let Some(name) = &handler.name {
                                    let exc_value = exception_instance(&e);
                                    self.globals.borrow_mut().insert(name.clone(), exc_value);
                                }
                                handled = Some(match self.exec_stmts(&handler.body) {
                                    Ok(inner) => inner,
                                    Err(inner) => Ctrl::Exc(inner),
                                });
                                break;
                            }
                        }
                        match handled {
                            Some(Ctrl::Fallthrough) => self.exec_stmts(orelse),
                            Some(other) => Ok(other),
                            None => Ok(Ctrl::Exc(e)),
                        }
                    }
                    other => {
                        if matches!(other, Ctrl::Fallthrough) && !orelse.is_empty() {
                            self.exec_stmts(orelse)
                        } else {
                            Ok(other)
                        }
                    }
                };
                if !finally.is_empty() {
                    let finally_result = self.exec_stmts(finally)?;
                    if !matches!(finally_result, Ctrl::Fallthrough) {
                        outcome = Ok(finally_result);
                    }
                }
                outcome
            }
        }
    }

    fn exception_matches(
        &mut self,
        exc: &PyException,
        class: &Option<Expr>,
    ) -> Result<bool, PyException> {
        let Some(class_expr) = class else {
            return Ok(true); // except без класса ловит всё
        };
        let value = self.eval(class_expr)?;
        let class_name = match &value {
            Value::Class(c) => c.name.clone(),
            Value::Tuple(items) => {
                // except (ValueError, TypeError)
                let names: Vec<String> = items
                    .iter()
                    .filter_map(|v| match v {
                        Value::Class(c) => Some(c.name.clone()),
                        _ => None,
                    })
                    .collect();
                return Ok(names.iter().any(|n| exception_inherits(&exc.class, n)));
            }
            _ => {
                return Err(PyException::new(
                    "TypeError",
                    "except ожидает класс исключения или кортеж",
                ));
            }
        };
        Ok(exception_inherits(&exc.class, &class_name))
    }

    fn raise_value(&mut self, value: &Value) -> PyException {
        match value {
            Value::Class(c) if c.exception => PyException::new(&c.name, ""),
            Value::Instance(inst) => {
                let args = inst
                    .attrs
                    .borrow()
                    .get("args")
                    .cloned()
                    .unwrap_or(Value::None);
                let message = match &args {
                    Value::Tuple(t) if !t.is_empty() => t[0].to_string_value().unwrap_or_default(),
                    Value::Str(s) => s.to_string(),
                    _ => String::new(),
                };
                let class = inst.class.name.clone();
                let unsupported = class == "RustgramUnsupportedApi";
                PyException {
                    class,
                    message,
                    unsupported,
                }
            }
            Value::Str(s) => PyException::new("Exception", s.to_string()),
            other => PyException::new(
                "TypeError",
                format!("нельзя вызвать raise с {}", other.repr()),
            ),
        }
    }

    fn define_class(
        &mut self,
        name: &str,
        bases: &[Expr],
        body: &[Stmt],
    ) -> Result<(), PyException> {
        let mut resolved_bases = Vec::new();
        let mut plugin_base = false;
        let mut exception = false;
        for base in bases {
            let value = self.eval(base)?;
            match &value {
                Value::Class(c) => {
                    plugin_base |= c.plugin_base;
                    exception |= c.exception;
                    resolved_bases.push(c.clone());
                }
                _ => {
                    return Err(PyException::new(
                        "TypeError",
                        format!(
                            "базовый класс {name} не найден (доступен только BasePlugin и исключения)"
                        ),
                    ));
                }
            }
        }
        let mut methods = HashMap::new();
        for stmt in body {
            match stmt {
                Stmt::FuncDef {
                    name: mname,
                    params,
                    body,
                } => {
                    methods.insert(
                        mname.clone(),
                        Rc::new(PyFunction {
                            name: mname.clone(),
                            params: params.clone(),
                            body: Rc::new(body.clone()),
                        }),
                    );
                }
                // Докстринги и присваивания на уровне класса выполняем
                // как обычные выражения (побочные эффекты допустимы).
                Stmt::Expr(_) => {}
                Stmt::Assign { targets, value } => {
                    // Становятся атрибутами класса у экземпляров.
                    let value = self.eval(value)?;
                    for target in targets {
                        if let Expr::Name(n) = target {
                            // Кладём в globals как «Класс.имя» — экземпляры
                            // читают атрибуты через класс-функции ниже.
                            let key = format!("__cls__{name}.{n}");
                            self.globals.borrow_mut().insert(key, value.clone());
                        }
                    }
                }
                _ => {}
            }
        }
        let class = Rc::new(PyClass {
            name: name.to_owned(),
            bases: resolved_bases,
            methods,
            plugin_base,
            exception,
        });
        self.globals
            .borrow_mut()
            .insert(name.to_owned(), Value::Class(class));
        Ok(())
    }

    pub fn assign(&mut self, target: &Expr, value: &Value) -> Result<(), PyException> {
        self.tick()?;
        match target {
            Expr::Name(name) => {
                self.globals
                    .borrow_mut()
                    .insert(name.clone(), value.clone());
                Ok(())
            }
            Expr::Attribute(obj, attr) => {
                let object = self.eval(obj)?;
                self.set_attr(&object, attr, value.clone())
            }
            Expr::Subscript {
                value: container,
                index,
            } => {
                let container = self.eval(container)?;
                let index = self.eval(index)?;
                match &container {
                    Value::List(l) => {
                        let i = index.as_index_int()?.resolve(l.borrow().len(), true)?;
                        l.borrow_mut()[i] = value.clone();
                        Ok(())
                    }
                    Value::Dict(d) => {
                        set_dict(d, &index, value.clone())?;
                        Ok(())
                    }
                    other => Err(PyException::new(
                        "TypeError",
                        format!("нельзя присвоить по индексу в {}", other.type_name()),
                    )),
                }
            }
            Expr::Tuple(items) | Expr::ListLit(items) => {
                let values: Vec<Value> = match value {
                    Value::Tuple(t) => t.as_ref().clone(),
                    Value::List(l) => l.borrow().clone(),
                    other => {
                        return Err(PyException::new(
                            "TypeError",
                            format!("нельзя распаковать {}", other.type_name()),
                        ));
                    }
                };
                if values.len() != items.len() {
                    return Err(PyException::new(
                        "ValueError",
                        format!(
                            "ожидалось {} значений, получено {}",
                            items.len(),
                            values.len()
                        ),
                    ));
                }
                for (item, v) in items.iter().zip(values.iter()) {
                    self.assign(item, v)?;
                }
                Ok(())
            }
            _other => Err(PyException::new(
                "TypeError",
                "недопустимая цель присваивания".to_owned(),
            )),
        }
    }

    fn set_attr(&mut self, obj: &Value, attr: &str, value: Value) -> Result<(), PyException> {
        match obj {
            Value::Instance(inst) => {
                inst.attrs.borrow_mut().insert(attr.to_owned(), value);
                Ok(())
            }
            Value::Native(n) => sdk::native_set_attr(&n.borrow(), attr, value),
            other => Err(PyException::new(
                "AttributeError",
                format!("нельзя записать атрибут {attr} в {}", other.type_name()),
            )),
        }
    }

    pub fn iterate(&mut self, value: &Value) -> Result<Vec<Value>, PyException> {
        Ok(match value {
            Value::List(l) => l.borrow().clone(),
            Value::Tuple(t) => t.as_ref().clone(),
            Value::Str(s) => s.chars().map(|c| Value::str(c.to_string())).collect(),
            Value::Dict(d) => d.borrow().iter().map(|(k, _)| k.clone()).collect(),
            Value::Native(n) => sdk::native_iterate(&n.borrow())?,
            Value::None => return Err(PyException::new("TypeError", "'NoneType' не итерируем")),
            other => {
                return Err(PyException::new(
                    "TypeError",
                    format!("{} не итерируем", other.type_name()),
                ));
            }
        })
    }

    pub fn eval(&mut self, expr: &Expr) -> Result<Value, PyException> {
        self.tick()?;
        match expr {
            Expr::IntLit(v) => Ok(Value::Int(*v)),
            Expr::FloatLit(v) => Ok(Value::Float(*v)),
            Expr::StrLit(s) => Ok(Value::str(s.clone())),
            Expr::BoolLit(b) => Ok(Value::Bool(*b)),
            Expr::NoneLit => Ok(Value::None),
            Expr::FString(parts) => {
                let mut out = String::new();
                for part in parts {
                    match part {
                        PyFStrPart::Lit(s) => out.push_str(s),
                        PyFStrPart::Expr { src, repr } => {
                            let sub = parse_module(&format!("__e = {src}"))
                                .map_err(|e| PyException::new("SyntaxError", e.to_string()))?;
                            let mut value = Value::None;
                            for stmt in &sub.body {
                                if let Stmt::Assign { value: v, .. } = stmt {
                                    value = self.eval(v)?;
                                }
                            }
                            if *repr {
                                let _ = write!(out, "{}", value.repr());
                            } else {
                                out.push_str(&value.to_string_value()?);
                            }
                        }
                    }
                }
                Ok(Value::str(out))
            }
            Expr::Name(name) => {
                self.globals.borrow().get(name).cloned().ok_or_else(|| {
                    PyException::new("NameError", format!("имя {name} не определено"))
                })
            }
            Expr::Tuple(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(self.eval(item)?);
                }
                Ok(Value::Tuple(Rc::new(out)))
            }
            Expr::ListLit(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(self.eval(item)?);
                }
                Ok(Value::List(Rc::new(RefCell::new(out))))
            }
            Expr::SetLit(items) => {
                // Множества представляем списком с уникальными элементами.
                let mut out: Vec<Value> = Vec::new();
                for item in items {
                    let v = self.eval(item)?;
                    if !out.iter().any(|x| values_eq(x, &v)) {
                        out.push(v);
                    }
                }
                Ok(Value::List(Rc::new(RefCell::new(out))))
            }
            Expr::DictLit(pairs) => {
                let dict = Rc::new(RefCell::new(Vec::with_capacity(pairs.len())));
                for (k, v) in pairs {
                    let key = self.eval(k)?;
                    let value = self.eval(v)?;
                    set_dict(&dict, &key, value)?;
                }
                Ok(Value::Dict(dict))
            }
            Expr::Unary(op, operand) => {
                let v = self.eval(operand)?;
                match (op, &v) {
                    (UnOp::Neg, Value::Int(i)) => Ok(Value::Int(-i)),
                    (UnOp::Neg, Value::Float(f)) => Ok(Value::Float(-f)),
                    (UnOp::Pos, Value::Int(i)) => Ok(Value::Int(*i)),
                    (UnOp::Pos, Value::Float(f)) => Ok(Value::Float(*f)),
                    (UnOp::Invert, Value::Int(i)) => Ok(Value::Int(!i)),
                    _ => Err(PyException::new(
                        "TypeError",
                        format!("унарная операция неприменима к {}", v.repr()),
                    )),
                }
            }
            Expr::Bin(op, l, r) => {
                let lv = self.eval(l)?;
                let rv = self.eval(r)?;
                self.binop(*op, &lv, &rv)
            }
            Expr::BoolOr(items) => {
                for item in items {
                    let v = self.eval(item)?;
                    if v.truthy() {
                        return Ok(v);
                    }
                }
                Ok(Value::Bool(false))
            }
            Expr::BoolAnd(items) => {
                let mut last = Value::Bool(true);
                for item in items {
                    last = self.eval(item)?;
                    if !last.truthy() {
                        return Ok(last);
                    }
                }
                Ok(last)
            }
            Expr::Not(operand) => Ok(Value::Bool(!self.eval(operand)?.truthy())),
            Expr::Compare(first, rest) => {
                let mut left = self.eval(first)?;
                for (op, right_expr) in rest {
                    let right = self.eval(right_expr)?;
                    let ok = match op {
                        CmpOp::Eq => values_eq(&left, &right),
                        CmpOp::NotEq => !values_eq(&left, &right),
                        CmpOp::Lt => compare(&left, &right)?.map(|o| o.is_lt()).unwrap_or(false),
                        CmpOp::LtEq => compare(&left, &right)?.map(|o| o.is_le()).unwrap_or(false),
                        CmpOp::Gt => compare(&left, &right)?.map(|o| o.is_gt()).unwrap_or(false),
                        CmpOp::GtEq => compare(&left, &right)?.map(|o| o.is_ge()).unwrap_or(false),
                        CmpOp::In => {
                            if let (Value::Str(needle), Value::Str(hay)) = (&left, &right) {
                                hay.contains(needle.as_ref())
                            } else {
                                let container = self.iterate(&right)?;
                                container.iter().any(|v| values_eq(v, &left))
                            }
                        }
                        CmpOp::NotIn => {
                            if let (Value::Str(needle), Value::Str(hay)) = (&left, &right) {
                                !hay.contains(needle.as_ref())
                            } else {
                                let container = self.iterate(&right)?;
                                !container.iter().any(|v| values_eq(v, &left))
                            }
                        }
                        CmpOp::Is => values_identical(&left, &right),
                        CmpOp::IsNot => !values_identical(&left, &right),
                    };
                    if !ok {
                        return Ok(Value::Bool(false));
                    }
                    left = right;
                }
                Ok(Value::Bool(true))
            }
            Expr::IfExp { test, body, orelse } => {
                if self.eval(test)?.truthy() {
                    self.eval(body)
                } else {
                    self.eval(orelse)
                }
            }
            Expr::Lambda { params, body } => {
                let func = Rc::new(PyFunction {
                    name: "<lambda>".to_owned(),
                    params: params.clone(),
                    body: Rc::new(vec![Stmt::Return(Some((**body).clone()))]),
                });
                Ok(Value::Function(func))
            }
            Expr::ListComp {
                elt,
                target,
                iter,
                ifs,
            } => {
                let items = self.eval(iter)?;
                let iter_values = self.iterate(&items)?;
                let mut out = Vec::new();
                for item in iter_values {
                    self.assign(target, &item)?;
                    let mut passes = true;
                    for cond in ifs {
                        if !self.eval(cond)?.truthy() {
                            passes = false;
                            break;
                        }
                    }
                    if passes {
                        out.push(self.eval(elt)?);
                    }
                }
                Ok(Value::List(Rc::new(RefCell::new(out))))
            }
            Expr::Attribute(obj, attr) => {
                let object = self.eval(obj)?;
                self.get_attr(&object, attr)
            }
            Expr::Subscript { value, index } => {
                let container = self.eval(value)?;
                if let Expr::Slice(start, stop, step) = index.as_ref() {
                    self.eval_slice(&container, start, stop, step)
                } else {
                    let index = self.eval(index)?;
                    self.subscript(&container, &index)
                }
            }
            Expr::Slice(..) => Err(PyException::new(
                "TypeError",
                "срез вне операции индексации",
            )),
            Expr::Call { func, args, kwargs } => {
                let callable = self.eval(func)?;
                let mut arg_values = Vec::with_capacity(args.len());
                for a in args {
                    arg_values.push(self.eval(a)?);
                }
                let mut kw_values = Vec::with_capacity(kwargs.len());
                for (name, value) in kwargs {
                    kw_values.push((name.clone(), self.eval(value)?));
                }
                self.call(&callable, arg_values, kw_values)
            }
        }
    }

    /// Срез списка/строки: a[start:stop:step].
    fn eval_slice(
        &mut self,
        container: &Value,
        start: &Option<Box<Expr>>,
        stop: &Option<Box<Expr>>,
        step: &Option<Box<Expr>>,
    ) -> Result<Value, PyException> {
        let len = match container {
            Value::List(l) => l.borrow().len(),
            Value::Str(s) => s.chars().count(),
            other => {
                return Err(PyException::new(
                    "TypeError",
                    format!("{} не поддерживает срезы", other.type_name()),
                ));
            }
        };
        let eval_part =
            |part: &Option<Box<Expr>>, interp: &mut Interp| -> Result<i64, PyException> {
                match part {
                    Some(e) => {
                        let v = interp.eval(e)?;
                        match v {
                            Value::Int(i) => Ok(i),
                            Value::Bool(b) => Ok(b as i64),
                            other => Err(PyException::new(
                                "TypeError",
                                format!("границы среза должны быть int, получено {}", other.repr()),
                            )),
                        }
                    }
                    None => Ok(i64::MIN), // маркер «не задано»
                }
            };
        let start_v = eval_part(start, self)?;
        let stop_v = eval_part(stop, self)?;
        let step_v = match step {
            Some(e) => match self.eval(e)? {
                Value::Int(i) => {
                    if i == 0 {
                        return Err(PyException::new(
                            "ValueError",
                            "шаг среза не может быть нулём",
                        ));
                    }
                    i
                }
                other => {
                    return Err(PyException::new(
                        "TypeError",
                        format!("шаг среза должен быть int, получено {}", other.repr()),
                    ));
                }
            },
            None => 1,
        };
        let resolve = |v: i64, default: i64| -> i64 {
            if v == i64::MIN {
                return default;
            }
            if v < 0 {
                (len as i64 + v).max(0)
            } else {
                v.min(len as i64)
            }
        };
        let (real_start, real_stop) = if step_v > 0 {
            (resolve(start_v, 0), resolve(stop_v, len as i64))
        } else {
            (
                resolve(start_v, len as i64 - 1),
                if stop_v == i64::MIN {
                    -1
                } else {
                    resolve(stop_v, -2)
                },
            )
        };
        let mut indices = Vec::new();
        if step_v > 0 {
            let mut i = real_start;
            while i < real_stop && i < len as i64 {
                indices.push(i as usize);
                i += step_v;
            }
        } else {
            let mut i = real_start;
            while i > real_stop && i >= 0 && i < len as i64 {
                indices.push(i as usize);
                i += step_v;
            }
        }
        match container {
            Value::List(l) => {
                let out: Vec<Value> = indices
                    .into_iter()
                    .filter_map(|i| l.borrow().get(i).cloned())
                    .collect();
                Ok(Value::List(Rc::new(RefCell::new(out))))
            }
            Value::Str(s) => {
                let chars: Vec<char> = s.chars().collect();
                let out: String = indices
                    .into_iter()
                    .filter_map(|i| chars.get(i).copied())
                    .collect();
                Ok(Value::str(out))
            }
            _ => unreachable!(),
        }
    }

    fn subscript(&mut self, container: &Value, index: &Value) -> Result<Value, PyException> {
        match (container, index) {
            (Value::List(l), other) => {
                let i = other.as_index_int()?.resolve(l.borrow().len(), true)?;
                l.borrow()
                    .get(i)
                    .cloned()
                    .ok_or_else(|| PyException::new("IndexError", "индекс вне диапазона"))
            }
            (Value::Tuple(t), other) => {
                let i = other.as_index_int()?.resolve(t.len(), true)?;
                t.get(i)
                    .cloned()
                    .ok_or_else(|| PyException::new("IndexError", "индекс вне диапазона"))
            }
            (Value::Str(s), other) => {
                let chars: Vec<char> = s.chars().collect();
                let i = other.as_index_int()?.resolve(chars.len(), true)?;
                chars
                    .get(i)
                    .map(|c| Value::str(c.to_string()))
                    .ok_or_else(|| PyException::new("IndexError", "индекс вне диапазона"))
            }
            (Value::Dict(d), key) => {
                for (k, v) in d.borrow().iter() {
                    if dict_key_eq(k, key) {
                        return Ok(v.clone());
                    }
                }
                Err(PyException::new(
                    "KeyError",
                    format!("ключ {} не найден", key.repr()),
                ))
            }
            (Value::Native(n), key) => sdk::native_subscript(&n.borrow(), key),
            (other, _) => Err(PyException::new(
                "TypeError",
                format!("{} не поддерживает индексацию", other.type_name()),
            )),
        }
    }

    pub fn get_attr(&mut self, obj: &Value, attr: &str) -> Result<Value, PyException> {
        match obj {
            Value::Instance(inst) => {
                if let Some(v) = inst.attrs.borrow().get(attr) {
                    return Ok(v.clone());
                }
                // Методы класса по цепочке наследования.
                if find_method(&inst.class, attr).is_some() {
                    return Ok(Value::Bound {
                        obj: inst.clone(),
                        name: attr.to_owned(),
                    });
                }
                if inst.class.plugin_base {
                    return sdk::plugin_base_attr(&self.sdk, inst, attr);
                }
                // Атрибуты, заданные на уровне класса.
                let key = format!("__cls__{}.{attr}", inst.class.name);
                if let Some(v) = self.globals.borrow().get(&key) {
                    return Ok(v.clone());
                }
                Err(PyException::new(
                    "AttributeError",
                    format!("у объекта нет атрибута «{attr}»"),
                ))
            }
            Value::Native(n) => sdk::native_get_attr(self, &n.borrow(), attr),
            Value::Class(c) => sdk::builtin_class_attr(c, attr),
            Value::Str(_) | Value::List(_) | Value::Dict(_) | Value::Tuple(_) => {
                // Методы значений: dispatch в call_method при вызове.
                Ok(Value::Method {
                    obj: Box::new(obj.clone()),
                    name: attr.to_owned(),
                })
            }
            other => Err(PyException::new(
                "AttributeError",
                format!("у {} нет атрибута «{attr}»", other.type_name()),
            )),
        }
    }

    /// Вызов значения (функция, метод, класс, нативный конструктор).
    pub fn call(
        &mut self,
        callable: &Value,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyException> {
        self.tick()?;
        match callable {
            Value::Function(func) => self.call_function(func, None, args, kwargs),
            Value::Bound { obj, name } => {
                if let Some(func) = find_method(&obj.class, name) {
                    let mut all_args = Vec::with_capacity(args.len() + 1);
                    all_args.push(Value::Instance(obj.clone()));
                    all_args.extend(args);
                    return self.call_function(&func, Some(obj.clone()), all_args, kwargs);
                }
                if obj.class.plugin_base {
                    return sdk::call_plugin_base_method(self, name, args, kwargs);
                }
                if name == "getName" {
                    return Ok(Value::str(self.sdk.borrow().plugin_name.clone()));
                }
                Err(PyException::new(
                    "AttributeError",
                    format!("метод «{name}» не найден"),
                ))
            }
            Value::Class(class) => {
                if class.plugin_base {
                    // BasePlugin() напрямую не вызывают, но на всякий случай.
                    let inst = Rc::new(PyInstance {
                        class: class.clone(),
                        attrs: RefCell::new(HashMap::new()),
                    });
                    return Ok(Value::Instance(inst));
                }
                if class.exception {
                    let message = match (args.first(), kwargs.first()) {
                        (Some(v), _) => v.to_string_value().unwrap_or_default(),
                        (None, Some((_, v))) => v.to_string_value().unwrap_or_default(),
                        (None, None) => String::new(),
                    };
                    let inst = Rc::new(PyInstance {
                        class: class.clone(),
                        attrs: RefCell::new(HashMap::new()),
                    });
                    inst.attrs
                        .borrow_mut()
                        .insert("args".to_owned(), Value::Tuple(Rc::new(args.clone())));
                    let _ = message;
                    return Ok(Value::Instance(inst));
                }
                // Экземпляр класса плагина.
                let inst = Rc::new(PyInstance {
                    class: class.clone(),
                    attrs: RefCell::new(HashMap::new()),
                });
                if let Some(init) = class.methods.get("__init__") {
                    let mut all_args = Vec::with_capacity(args.len() + 1);
                    all_args.push(Value::Instance(inst.clone()));
                    all_args.extend(args);
                    self.call_function(init, Some(inst.clone()), all_args, kwargs)?;
                }
                Ok(Value::Instance(inst))
            }
            Value::Native(n) => sdk::call_native(self, &n.borrow(), args, kwargs),
            Value::Method { obj, name } => {
                let obj = obj.as_ref().clone();
                self.call_method(&obj, name, args, kwargs)
            }
            other => Err(PyException::new(
                "TypeError",
                format!("{} не вызываем", other.type_name()),
            )),
        }
    }

    pub fn call_function(
        &mut self,
        func: &Rc<PyFunction>,
        _self_instance: Option<Rc<PyInstance>>,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyException> {
        // Привязка параметров.
        let mut locals: HashMap<String, Value> = HashMap::new();
        let mut positional = 0usize;
        for (i, param) in func.params.iter().enumerate() {
            if i < args.len() {
                locals.insert(param.name.clone(), args[i].clone());
                positional += 1;
            } else if let Some((_, v)) = kwargs.iter().find(|(n, _)| n == &param.name) {
                locals.insert(param.name.clone(), v.clone());
            } else if let Some(default) = &param.default {
                let value = self.eval(default)?;
                locals.insert(param.name.clone(), value);
            } else {
                return Err(PyException::new(
                    "TypeError",
                    format!("{}(): не хватает аргумента {}", func.name, param.name),
                ));
            }
        }
        let _ = positional;
        // Лишние позиционные/именованные аргументы игнорируем, как это
        // делает обёртка SDK exteraGram (методы хуков вызваются по спецификации).

        // Выполняем тело с локальной областью поверх globals.
        let saved: Vec<(String, Option<Value>)> = locals
            .keys()
            .map(|k| (k.clone(), self.globals.borrow().get(k).cloned()))
            .collect();
        self.globals.borrow_mut().extend(locals);
        let result = self.exec_stmts(&func.body);
        for (name, previous) in saved {
            match previous {
                Some(v) => {
                    self.globals.borrow_mut().insert(name, v);
                }
                None => {
                    self.globals.borrow_mut().remove(&name);
                }
            }
        }
        match result {
            Ok(Ctrl::Return(v)) => Ok(v),
            Ok(Ctrl::Exc(e)) | Err(e) => Err(e),
            Ok(_) => Ok(Value::None),
        }
    }

    fn binop(&mut self, op: BinOp, l: &Value, r: &Value) -> Result<Value, PyException> {
        match (l, r) {
            (Value::Int(a), Value::Int(b)) => match op {
                BinOp::Add => Ok(Value::Int(a.wrapping_add(*b))),
                BinOp::Sub => Ok(Value::Int(a.wrapping_sub(*b))),
                BinOp::Mul => Ok(Value::Int(a.wrapping_mul(*b))),
                BinOp::Div => {
                    if *b == 0 {
                        Err(PyException::new("ZeroDivisionError", "деление на ноль"))
                    } else {
                        Ok(Value::Float(*a as f64 / *b as f64))
                    }
                }
                BinOp::FloorDiv => {
                    if *b == 0 {
                        Err(PyException::new("ZeroDivisionError", "деление на ноль"))
                    } else {
                        Ok(Value::Int(a.div_euclid(*b)))
                    }
                }
                BinOp::Mod => {
                    if *b == 0 {
                        Err(PyException::new("ZeroDivisionError", "деление на ноль"))
                    } else {
                        Ok(Value::Int(a.rem_euclid(*b)))
                    }
                }
                BinOp::Pow => {
                    if *b < 0 {
                        Ok(Value::Float((*a as f64).powi(*b as i32)))
                    } else {
                        Ok(Value::Int(a.pow((*b).min(u32::MAX as i64) as u32)))
                    }
                }
                BinOp::BitAnd => Ok(Value::Int(a & b)),
                BinOp::BitOr => Ok(Value::Int(a | b)),
                BinOp::BitXor => Ok(Value::Int(a ^ b)),
                BinOp::Shl => Ok(Value::Int(a.wrapping_shl(*b as u32))),
                BinOp::Shr => Ok(Value::Int(a.wrapping_shr(*b as u32))),
                BinOp::MatMul => Err(PyException::unsupported_api(
                    "оператор @ (matmul) не поддерживается в плагинах Rustgram",
                )),
            },
            (Value::Float(_) | Value::Int(_), Value::Float(_) | Value::Int(_)) => {
                let a = num_f64(l)?;
                let b = num_f64(r)?;
                Ok(match op {
                    BinOp::Add => Value::Float(a + b),
                    BinOp::Sub => Value::Float(a - b),
                    BinOp::Mul => Value::Float(a * b),
                    BinOp::Div => {
                        if b == 0.0 {
                            return Err(PyException::new("ZeroDivisionError", "деление на ноль"));
                        }
                        Value::Float(a / b)
                    }
                    BinOp::FloorDiv => Value::Float((a / b).floor()),
                    BinOp::Mod => Value::Float(a % b),
                    BinOp::Pow => Value::Float(a.powf(b)),
                    _ => {
                        return Err(PyException::new(
                            "TypeError",
                            "битовые операции не применимы к float",
                        ));
                    }
                })
            }
            (Value::Str(a), Value::Str(b)) => match op {
                BinOp::Add => Ok(Value::str(format!("{a}{b}"))),
                BinOp::Mod => self.percent_format(a, &[Value::Str(b.clone())]),
                _ => Err(PyException::new(
                    "TypeError",
                    "строки поддерживают только + и %",
                )),
            },
            (Value::Str(a), Value::Tuple(items)) => match op {
                // "%s=%d" % ("x", 7)
                BinOp::Mod => self.percent_format(a, items),
                _ => Err(PyException::new(
                    "TypeError",
                    "строки поддерживают только + и %",
                )),
            },
            (Value::Str(a), other) => match op {
                // "%d" % 7
                BinOp::Mod => self.percent_format(a, std::slice::from_ref(other)),
                _ => Err(PyException::new(
                    "TypeError",
                    format!("операция % неприменима к str и {}", other.type_name()),
                )),
            },
            (Value::List(a), Value::List(b)) => match op {
                BinOp::Add => {
                    let mut out = a.borrow().clone();
                    out.extend(b.borrow().iter().cloned());
                    Ok(Value::List(Rc::new(RefCell::new(out))))
                }
                BinOp::Mul
                | BinOp::Mod
                | BinOp::Div
                | BinOp::Sub
                | BinOp::FloorDiv
                | BinOp::Pow
                | BinOp::BitAnd
                | BinOp::BitOr
                | BinOp::BitXor
                | BinOp::Shl
                | BinOp::Shr
                | BinOp::MatMul => Err(PyException::new(
                    "TypeError",
                    "списки поддерживают только +",
                )),
            },
            _ => Err(PyException::new(
                "TypeError",
                format!(
                    "операция {:?} неприменима к {} и {}",
                    op,
                    l.repr(),
                    r.repr()
                ),
            )),
        }
    }

    /// Простое форматирование "%s %d" % (a, b) и "%s" % a.
    fn percent_format(&mut self, format: &str, items: &[Value]) -> Result<Value, PyException> {
        let mut out = String::new();
        let mut chars = format.chars().peekable();
        let mut index = 0usize;
        while let Some(c) = chars.next() {
            if c != '%' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('%') => out.push('%'),
                Some(spec @ ('s' | 'd' | 'i' | 'f' | 'r' | 'x')) => {
                    let item = items.get(index).cloned().ok_or_else(|| {
                        PyException::new(
                            "TypeError",
                            "недостаточно аргументов для форматной строки",
                        )
                    })?;
                    index += 1;
                    match spec {
                        's' => out.push_str(&item.to_string_value()?),
                        'd' | 'i' => {
                            out.push_str(&int_of(&item)?.to_string());
                        }
                        'f' => {
                            let n = num_f64(&item)?;
                            let _ = write!(out, "{n:.6}");
                        }
                        'r' => out.push_str(&item.repr()),
                        'x' => {
                            let n = int_of(&item)?;
                            let _ = write!(out, "{n:x}");
                        }
                        _ => unreachable!(),
                    }
                }
                Some(other) => {
                    return Err(PyException::new(
                        "ValueError",
                        format!("неподдерживаемый формат %{other}"),
                    ));
                }
                None => out.push('%'),
            }
        }
        Ok(Value::str(out))
    }
}

fn int_of(v: &Value) -> Result<i64, PyException> {
    match v {
        Value::Int(i) => Ok(*i),
        Value::Float(f) => Ok(*f as i64),
        Value::Bool(b) => Ok(*b as i64),
        Value::Str(s) => s.trim().parse::<i64>().map_err(|_| {
            PyException::new("ValueError", format!("нельзя преобразовать в int: '{s}'"))
        }),
        other => Err(PyException::new(
            "TypeError",
            format!("нельзя преобразовать в int: {}", other.repr()),
        )),
    }
}

fn num_f64(v: &Value) -> Result<f64, PyException> {
    match v {
        Value::Int(i) => Ok(*i as f64),
        Value::Float(f) => Ok(*f),
        Value::Bool(b) => Ok(*b as i64 as f64),
        other => Err(PyException::new(
            "TypeError",
            format!("ожидается число, получено {}", other.repr()),
        )),
    }
}

impl Value {
    fn as_index_int(&self) -> Result<IndexInt, PyException> {
        match self {
            Value::Int(i) => Ok(IndexInt::Int(*i)),
            Value::Bool(b) => Ok(IndexInt::Int(*b as i64)),
            other => Err(PyException::new(
                "TypeError",
                format!("индекс должен быть int, получено {}", other.repr()),
            )),
        }
    }
}

enum IndexInt {
    Int(i64),
}

impl IndexInt {
    fn resolve(self, len: usize, _negatives: bool) -> Result<usize, PyException> {
        match self {
            IndexInt::Int(i) if i < 0 => {
                let idx = len as i64 + i;
                if idx < 0 {
                    Err(PyException::new("IndexError", "индекс вне диапазона"))
                } else {
                    Ok(idx as usize)
                }
            }
            IndexInt::Int(i) => {
                if i as usize >= len {
                    Err(PyException::new("IndexError", "индекс вне диапазона"))
                } else {
                    Ok(i as usize)
                }
            }
        }
    }
}

pub fn find_method(class: &Rc<PyClass>, name: &str) -> Option<Rc<PyFunction>> {
    if let Some(m) = class.methods.get(name) {
        return Some(m.clone());
    }
    for base in &class.bases {
        if let Some(m) = find_method(base, name) {
            return Some(m);
        }
    }
    None
}

fn exception_inherits(class: &str, base: &str) -> bool {
    if class == base {
        return true;
    }
    if base == "Exception" {
        return matches!(
            class,
            "Exception"
                | "ValueError"
                | "TypeError"
                | "KeyError"
                | "IndexError"
                | "AttributeError"
                | "RuntimeError"
                | "ZeroDivisionError"
                | "NameError"
                | "ImportError"
                | "SyntaxError"
                | "RustgramUnsupportedApi"
        ) || !is_builtin_exception(class);
    }
    if base == "RustgramUnsupportedApi" {
        return false;
    }
    false
}

fn is_builtin_exception(class: &str) -> bool {
    matches!(
        class,
        "Exception"
            | "ValueError"
            | "TypeError"
            | "KeyError"
            | "IndexError"
            | "AttributeError"
            | "RuntimeError"
            | "ZeroDivisionError"
            | "NameError"
            | "ImportError"
            | "SyntaxError"
            | "RustgramUnsupportedApi"
    )
}

fn exception_instance(exc: &PyException) -> Value {
    // Лёгкий объект исключения: str(e) == сообщение, e.args == (сообщение,).
    let inst = Rc::new(PyInstance {
        class: Rc::new(PyClass {
            name: exc.class.clone(),
            bases: Vec::new(),
            methods: HashMap::new(),
            plugin_base: false,
            exception: true,
        }),
        attrs: RefCell::new(HashMap::new()),
    });
    inst.attrs.borrow_mut().insert(
        "args".to_owned(),
        Value::Tuple(Rc::new(vec![Value::str(exc.message.clone())])),
    );
    inst.attrs
        .borrow_mut()
        .insert("__str_hint__".to_owned(), Value::str(exc.message.clone()));
    Value::Instance(inst)
}

pub fn values_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::None, Value::None) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Float(x), Value::Float(y)) => x == y,
        (Value::Int(x), Value::Float(y)) | (Value::Float(y), Value::Int(x)) => *x as f64 == *y,
        (Value::Str(x), Value::Str(y)) => x == y,
        (Value::List(x), Value::List(y)) => {
            let xb = x.borrow();
            let yb = y.borrow();
            xb.len() == yb.len() && xb.iter().zip(yb.iter()).all(|(a, b)| values_eq(a, b))
        }
        (Value::Tuple(x), Value::Tuple(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(a, b)| values_eq(a, b))
        }
        (Value::Dict(x), Value::Dict(y)) => {
            let xb = x.borrow();
            let yb = y.borrow();
            xb.len() == yb.len()
                && xb.iter().all(|(k, v)| {
                    yb.iter()
                        .any(|(k2, v2)| dict_key_eq(k, k2) && values_eq(v, v2))
                })
        }
        (Value::Class(x), Value::Class(y)) => Rc::ptr_eq(x, y) || x.name == y.name,
        (Value::Instance(x), Value::Instance(y)) => Rc::ptr_eq(x, y),
        (Value::Native(x), Value::Native(y)) => sdk::native_eq(&x.borrow(), &y.borrow()),
        (Value::Method { obj: a, name: n1 }, Value::Method { obj: b, name: n2 }) => {
            n1 == n2 && values_identical(a, b)
        }
        _ => false,
    }
}

fn values_identical(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::None, Value::None) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Str(x), Value::Str(y)) => Rc::ptr_eq(x, y),
        (Value::List(x), Value::List(y)) => Rc::ptr_eq(x, y),
        (Value::Instance(x), Value::Instance(y)) => Rc::ptr_eq(x, y),
        (Value::Native(x), Value::Native(y)) => Rc::ptr_eq(x, y),
        _ => values_eq(a, b),
    }
}

#[derive(PartialEq, PartialOrd, Clone, Copy)]
enum CmpOrder {
    Less,
    Equal,
    Greater,
}

impl CmpOrder {
    fn is_lt(self) -> bool {
        self == CmpOrder::Less
    }
    fn is_le(self) -> bool {
        self != CmpOrder::Greater
    }
    fn is_gt(self) -> bool {
        self == CmpOrder::Greater
    }
    fn is_ge(self) -> bool {
        self != CmpOrder::Less
    }
}

fn compare(a: &Value, b: &Value) -> Result<Option<CmpOrder>, PyException> {
    Ok(match (a, b) {
        (Value::Int(x), Value::Int(y)) => Some(ordering(x.cmp(y))),
        (Value::Str(x), Value::Str(y)) => Some(ordering(x.cmp(y))),
        (Value::Float(x), Value::Float(y)) => x.partial_cmp(y).map(ordering),
        (Value::Int(x), Value::Float(y)) => (*x as f64).partial_cmp(y).map(ordering),
        (Value::Float(x), Value::Int(y)) => x.partial_cmp(&(*y as f64)).map(ordering),
        (Value::List(x), Value::List(y)) => {
            let xb = x.borrow();
            let yb = y.borrow();
            let mut result = CmpOrder::Equal;
            for (xv, yv) in xb.iter().zip(yb.iter()) {
                match compare(xv, yv)? {
                    Some(CmpOrder::Equal) => continue,
                    Some(other) => {
                        result = other;
                        break;
                    }
                    None => return Ok(None),
                }
            }
            if result == CmpOrder::Equal && xb.len() != yb.len() {
                result = if xb.len() < yb.len() {
                    CmpOrder::Less
                } else {
                    CmpOrder::Greater
                };
            }
            Some(result)
        }
        _ => None,
    })
}

use std::cmp::Ordering;

fn ordering(o: Ordering) -> CmpOrder {
    match o {
        Ordering::Less => CmpOrder::Less,
        Ordering::Equal => CmpOrder::Equal,
        Ordering::Greater => CmpOrder::Greater,
    }
}

pub fn dict_key_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Str(x), Value::Str(y)) => x == y,
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Str(x), _) => x.to_string() == b.to_string_value().unwrap_or_default(),
        _ => values_eq(a, b),
    }
}

pub fn set_dict(
    dict: &Rc<RefCell<Vec<(Value, Value)>>>,
    key: &Value,
    value: Value,
) -> Result<(), PyException> {
    if !matches!(
        key,
        Value::Str(_) | Value::Int(_) | Value::Bool(_) | Value::Float(_)
    ) {
        return Err(PyException::new(
            "TypeError",
            "ключами словаря могут быть только строки и числа",
        ));
    }
    let mut d = dict.borrow_mut();
    for (k, v) in d.iter_mut() {
        if dict_key_eq(k, key) {
            *v = value;
            return Ok(());
        }
    }
    d.push((key.clone(), value));
    Ok(())
}

// ---------------------------------------------------------------------------
// Встроенные функции (len, str, range, ...)
// ---------------------------------------------------------------------------

impl Interp {
    /// Регистрирует встроенные имена в globals.
    pub fn install_builtins(&mut self) {
        let mut g = self.globals.borrow_mut();
        g.insert(
            "len".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("len")))),
        );
        g.insert(
            "str".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("str")))),
        );
        g.insert(
            "int".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("int")))),
        );
        g.insert(
            "float".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("float")))),
        );
        g.insert(
            "bool".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("bool")))),
        );
        g.insert(
            "repr".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("repr")))),
        );
        g.insert(
            "isinstance".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("isinstance")))),
        );
        g.insert(
            "getattr".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("getattr")))),
        );
        g.insert(
            "setattr".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("setattr")))),
        );
        g.insert(
            "hasattr".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("hasattr")))),
        );
        g.insert(
            "range".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("range")))),
        );
        g.insert(
            "enumerate".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("enumerate")))),
        );
        g.insert(
            "min".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("min")))),
        );
        g.insert(
            "max".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("max")))),
        );
        g.insert(
            "abs".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("abs")))),
        );
        g.insert(
            "round".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("round")))),
        );
        g.insert(
            "sum".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("sum")))),
        );
        g.insert(
            "sorted".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("sorted")))),
        );
        g.insert(
            "list".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("list")))),
        );
        g.insert(
            "dict".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("dict")))),
        );
        g.insert(
            "tuple".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("tuple")))),
        );
        g.insert(
            "print".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("print")))),
        );
        g.insert(
            "type".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("type")))),
        );
        g.insert(
            "ord".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("ord")))),
        );
        g.insert(
            "chr".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("chr")))),
        );
        g.insert(
            "any".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("any")))),
        );
        g.insert(
            "all".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("all")))),
        );
        g.insert(
            "map".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("map")))),
        );
        g.insert(
            "filter".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("filter")))),
        );
        g.insert(
            "zip".to_owned(),
            Value::Native(Rc::new(RefCell::new(Native::Builtin("zip")))),
        );
        g.insert("Exception".to_owned(), exception_class("Exception"));
        g.insert("ValueError".to_owned(), exception_class("ValueError"));
        g.insert("TypeError".to_owned(), exception_class("TypeError"));
        g.insert("KeyError".to_owned(), exception_class("KeyError"));
        g.insert("IndexError".to_owned(), exception_class("IndexError"));
        g.insert(
            "AttributeError".to_owned(),
            exception_class("AttributeError"),
        );
        g.insert("RuntimeError".to_owned(), exception_class("RuntimeError"));
        g.insert(
            "ZeroDivisionError".to_owned(),
            exception_class("ZeroDivisionError"),
        );
        g.insert("NameError".to_owned(), exception_class("NameError"));
        g.insert("ImportError".to_owned(), exception_class("ImportError"));
        g.insert("SyntaxError".to_owned(), exception_class("SyntaxError"));
    }

    pub fn call_builtin(
        &mut self,
        name: &str,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyException> {
        match name {
            "len" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                Ok(Value::Int(match &v {
                    Value::Str(s) => s.chars().count() as i64,
                    Value::List(l) => l.borrow().len() as i64,
                    Value::Tuple(t) => t.len() as i64,
                    Value::Dict(d) => d.borrow().len() as i64,
                    Value::Native(n) => sdk::native_len(&n.borrow())?,
                    other => {
                        return Err(PyException::new(
                            "TypeError",
                            format!("len() неприменим к {}", other.type_name()),
                        ));
                    }
                }))
            }
            "str" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                Ok(Value::str(v.to_string_value()?))
            }
            "int" => {
                let v = args.first().cloned().unwrap_or(Value::Int(0));
                Ok(Value::Int(int_of(&v)?))
            }
            "float" => {
                let v = args.first().cloned().unwrap_or(Value::Float(0.0));
                match &v {
                    Value::Str(s) => s.trim().parse::<f64>().map(Value::Float).map_err(|_| {
                        PyException::new(
                            "ValueError",
                            format!("нельзя преобразовать во float: '{s}'"),
                        )
                    }),
                    other => Ok(Value::Float(num_f64(other)?)),
                }
            }
            "bool" => {
                let v = args.first().cloned().unwrap_or(Value::Bool(false));
                Ok(Value::Bool(v.truthy()))
            }
            "repr" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                Ok(Value::str(v.repr()))
            }
            "isinstance" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                let class = args.get(1).cloned().unwrap_or(Value::None);
                let builtin_name = |value: &Value| -> Option<String> {
                    if let Value::Native(n) = value
                        && let sdk::Native::Builtin(name) = &*n.borrow()
                    {
                        return Some(name.to_string());
                    }
                    None
                };
                let matches_one = |value: &Value| -> bool {
                    match value {
                        Value::Class(c) => value_is_instance_of(&v, &c.name),
                        Value::Native(_) => {
                            let name = builtin_name(value).unwrap_or_default();
                            matches!(
                                name.as_str(),
                                "str" | "int" | "float" | "bool" | "list" | "dict" | "tuple"
                            ) && value_is_instance_of(&v, &name)
                        }
                        _ => false,
                    }
                };
                match &class {
                    Value::Class(_) | Value::Native(_) => Ok(Value::Bool(matches_one(&class))),
                    Value::Tuple(items) => Ok(Value::Bool(items.iter().any(matches_one))),
                    _ => Err(PyException::new(
                        "TypeError",
                        "isinstance ожидает класс или кортеж классов",
                    )),
                }
            }
            "getattr" => {
                let obj = args.first().cloned().unwrap_or(Value::None);
                let name = args.get(1).cloned().unwrap_or(Value::None);
                let default = args.get(2).cloned();
                let key = name.to_string_value()?;
                match self.get_attr(&obj, &key) {
                    Ok(v) => Ok(v),
                    Err(e) => match default {
                        Some(d) => Ok(d),
                        None => Err(e),
                    },
                }
            }
            "setattr" => {
                let obj = args.first().cloned().unwrap_or(Value::None);
                let name = args.get(1).cloned().unwrap_or(Value::None);
                let value = args.get(2).cloned().unwrap_or(Value::None);
                let key = name.to_string_value()?;
                self.set_attr(&obj, &key, value)?;
                Ok(Value::None)
            }
            "hasattr" => {
                let obj = args.first().cloned().unwrap_or(Value::None);
                let name = args.get(1).cloned().unwrap_or(Value::None);
                let key = name.to_string_value()?;
                Ok(Value::Bool(self.get_attr(&obj, &key).is_ok()))
            }
            "range" => {
                let mut nums = Vec::new();
                match args.len() {
                    1 => {
                        let end = int_of(&args[0])?;
                        for i in 0..end.max(0) {
                            nums.push(Value::Int(i));
                        }
                    }
                    2 => {
                        let start = int_of(&args[0])?;
                        let end = int_of(&args[1])?;
                        for i in start..end.max(start) {
                            nums.push(Value::Int(i));
                        }
                    }
                    3 => {
                        let start = int_of(&args[0])?;
                        let end = int_of(&args[1])?;
                        let step = int_of(&args[2])?;
                        if step == 0 {
                            return Err(PyException::new(
                                "ValueError",
                                "шаг range() не может быть нулём",
                            ));
                        }
                        let mut i = start;
                        while (step > 0 && i < end) || (step < 0 && i > end) {
                            nums.push(Value::Int(i));
                            i += step;
                        }
                    }
                    _ => {
                        return Err(PyException::new(
                            "TypeError",
                            "range принимает 1–3 аргумента",
                        ));
                    }
                }
                Ok(Value::List(Rc::new(RefCell::new(nums))))
            }
            "enumerate" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                let items = self.iterate(&v)?;
                let mut out = Vec::with_capacity(items.len());
                for (i, item) in items.into_iter().enumerate() {
                    out.push(Value::Tuple(Rc::new(vec![Value::Int(i as i64), item])));
                }
                Ok(Value::List(Rc::new(RefCell::new(out))))
            }
            "min" | "max" => {
                let is_min = name == "min";
                let candidates: Vec<Value> = if args.len() == 1 {
                    self.iterate(&args[0])?
                } else {
                    args.clone()
                };
                let mut best: Option<Value> = None;
                for v in candidates {
                    match &best {
                        None => best = Some(v),
                        Some(current) => {
                            let ord = compare(&v, current)?.ok_or_else(|| {
                                PyException::new("TypeError", "нельзя сравнить значения")
                            })?;
                            if (is_min && ord.is_lt()) || (!is_min && ord.is_gt()) {
                                best = Some(v);
                            }
                        }
                    }
                }
                best.ok_or_else(|| PyException::new("ValueError", "пустая последовательность"))
            }
            "abs" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                match &v {
                    Value::Int(i) => Ok(Value::Int(i.abs())),
                    Value::Float(f) => Ok(Value::Float(f.abs())),
                    other => Err(PyException::new(
                        "TypeError",
                        format!("abs() неприменим к {}", other.type_name()),
                    )),
                }
            }
            "round" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                let digits = args.get(1).map(int_of).transpose()?.unwrap_or(0);
                let f = num_f64(&v)?;
                let factor = 10f64.powi(digits as i32);
                Ok(Value::Float((f * factor).round() / factor))
            }
            "sum" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                let items = self.iterate(&v)?;
                let mut total = 0f64;
                let mut is_int = true;
                for item in items {
                    match item {
                        Value::Int(i) => total += i as f64,
                        Value::Float(f) => {
                            is_int = false;
                            total += f;
                        }
                        other => {
                            return Err(PyException::new(
                                "TypeError",
                                format!("sum: не число {}", other.repr()),
                            ));
                        }
                    }
                }
                Ok(if is_int {
                    Value::Int(total as i64)
                } else {
                    Value::Float(total)
                })
            }
            "sorted" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                let reverse = kwargs
                    .iter()
                    .find(|(n, _)| n == "reverse")
                    .map(|(_, v)| v.truthy())
                    .unwrap_or(false);
                let mut items = self.iterate(&v)?;
                items.sort_by(|a, b| {
                    compare(a, b)
                        .ok()
                        .flatten()
                        .map(|o| match o {
                            CmpOrder::Less => Ordering::Less,
                            CmpOrder::Equal => Ordering::Equal,
                            CmpOrder::Greater => Ordering::Greater,
                        })
                        .unwrap_or(Ordering::Equal)
                });
                if reverse {
                    items.reverse();
                }
                Ok(Value::List(Rc::new(RefCell::new(items))))
            }
            "list" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                let items = self.iterate(&v)?;
                Ok(Value::List(Rc::new(RefCell::new(items))))
            }
            "dict" => {
                let dict = Rc::new(RefCell::new(Vec::<(Value, Value)>::new()));
                if let Some(v) = args.first() {
                    match v {
                        Value::Dict(other) => {
                            *dict.borrow_mut() = other.borrow().clone();
                        }
                        Value::List(items) => {
                            for pair in items.borrow().iter() {
                                if let Value::Tuple(t) = pair
                                    && t.len() == 2
                                {
                                    set_dict(&dict, &t[0], t[1].clone())?;
                                }
                            }
                        }
                        _ => {}
                    }
                }
                for (k, v) in kwargs {
                    set_dict(&dict, &Value::str(k), v)?;
                }
                Ok(Value::Dict(dict))
            }
            "tuple" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                let items = self.iterate(&v)?;
                Ok(Value::Tuple(Rc::new(items)))
            }
            "print" => {
                // print ведёт в лог плагина, как logger.info.
                let parts: Vec<String> = args
                    .iter()
                    .map(|v| v.to_string_value())
                    .collect::<Result<_, _>>()?;
                let message = parts.join(" ");
                self.sdk.borrow_mut().log("info", &message);
                Ok(Value::None)
            }
            "type" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                Ok(Value::str(v.type_name()))
            }
            "ord" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                let s = v.to_string_value()?;
                s.chars()
                    .next()
                    .map(|c| Value::Int(c as i64))
                    .ok_or_else(|| PyException::new("TypeError", "ord() пустой строки"))
            }
            "chr" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                let i = int_of(&v)?;
                char::from_u32(i as u32)
                    .map(|c| Value::str(c.to_string()))
                    .ok_or_else(|| PyException::new("ValueError", "некорректный код символа"))
            }
            "any" | "all" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                let items = self.iterate(&v)?;
                Ok(Value::Bool(if name == "any" {
                    items.iter().any(|v| v.truthy())
                } else {
                    items.iter().all(|v| v.truthy())
                }))
            }
            "map" => {
                let f = args.first().cloned().unwrap_or(Value::None);
                let v = args.get(1).cloned().unwrap_or(Value::None);
                let items = self.iterate(&v)?;
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(self.call(&f, vec![item], Vec::new())?);
                }
                Ok(Value::List(Rc::new(RefCell::new(out))))
            }
            "filter" => {
                let f = args.first().cloned().unwrap_or(Value::None);
                let v = args.get(1).cloned().unwrap_or(Value::None);
                let items = self.iterate(&v)?;
                let mut out = Vec::new();
                for item in items {
                    if self.call(&f, vec![item.clone()], Vec::new())?.truthy() {
                        out.push(item);
                    }
                }
                Ok(Value::List(Rc::new(RefCell::new(out))))
            }
            "zip" => {
                let mut seqs = Vec::new();
                for a in &args {
                    seqs.push(self.iterate(a)?);
                }
                let len = seqs.iter().map(|s| s.len()).min().unwrap_or(0);
                let mut out = Vec::with_capacity(len);
                for i in 0..len {
                    let tuple: Vec<Value> = seqs.iter().map(|s| s[i].clone()).collect();
                    out.push(Value::Tuple(Rc::new(tuple)));
                }
                Ok(Value::List(Rc::new(RefCell::new(out))))
            }
            other => Err(PyException::new(
                "NameError",
                format!("встроенная функция {other} не поддерживается интерпретатором плагинов"),
            )),
        }
    }

    /// Вызов метода значения: `obj.method(...)`.
    pub fn call_method(
        &mut self,
        obj: &Value,
        method: &str,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyException> {
        match obj {
            Value::Str(_) => self.call_str_method(obj, method, args, kwargs),
            Value::List(_) => self.call_list_method(obj, method, args),
            Value::Dict(_) => self.call_dict_method(obj, method, args),
            Value::Native(n) => sdk::call_native_method(self, &n.borrow(), method, args, kwargs),
            Value::Instance(inst) => {
                // Метод мог быть передан без Bound (редко).
                if let Some(func) = find_method(&inst.class, method) {
                    let mut all = vec![obj.clone()];
                    all.extend(args);
                    return self.call_function(&func, Some(inst.clone()), all, kwargs);
                }
                if inst.class.plugin_base {
                    return sdk::call_plugin_base_method(self, method, args, kwargs);
                }
                Err(PyException::new(
                    "AttributeError",
                    format!("метод «{method}» не найден"),
                ))
            }
            other => Err(PyException::new(
                "AttributeError",
                format!("у {} нет метода «{method}»", other.type_name()),
            )),
        }
    }

    fn call_str_method(
        &mut self,
        obj: &Value,
        method: &str,
        mut args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
    ) -> Result<Value, PyException> {
        let s = obj.to_string_value()?;
        let arg_str = |i: usize| -> Result<String, PyException> {
            args.get(i)
                .cloned()
                .unwrap_or(Value::None)
                .to_string_value()
        };
        let arg_int = |i: usize, default: i64| -> Result<i64, PyException> {
            match args.get(i) {
                Some(v) => int_of(v),
                None => Ok(default),
            }
        };
        let prefix_matches =
            |prefixes: &[String]| -> bool { prefixes.iter().any(|p| s.starts_with(p.as_str())) };
        Ok(match method {
            "startswith" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                match &v {
                    Value::Tuple(items) => {
                        let prefixes: Vec<String> = items
                            .iter()
                            .map(|v| v.to_string_value())
                            .collect::<Result<_, _>>()?;
                        Value::Bool(prefix_matches(&prefixes))
                    }
                    other => Value::Bool(s.starts_with(&other.to_string_value()?)),
                }
            }
            "endswith" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                match &v {
                    Value::Tuple(items) => {
                        let suffixes: Vec<String> = items
                            .iter()
                            .map(|v| v.to_string_value())
                            .collect::<Result<_, _>>()?;
                        Value::Bool(suffixes.iter().any(|p| s.ends_with(p.as_str())))
                    }
                    other => Value::Bool(s.ends_with(&other.to_string_value()?)),
                }
            }
            "strip" | "lstrip" | "rstrip" => {
                let chars: Option<Vec<char>> = match args.first() {
                    Some(v) => Some(v.to_string_value()?.chars().collect()),
                    None => None,
                };
                let f = |c: char| {
                    chars
                        .as_ref()
                        .map_or(c.is_whitespace(), |set| set.contains(&c))
                };
                Value::str(match method {
                    "strip" => s.trim_matches(f).to_owned(),
                    "lstrip" => s.trim_start_matches(f).to_owned(),
                    _ => s.trim_end_matches(f).to_owned(),
                })
            }
            "split" | "rsplit" => {
                let maxsplit = match kwargs.iter().find(|(n, _)| n == "maxsplit") {
                    Some((_, v)) => int_of(v)?,
                    None => arg_int(1, -1)?,
                };
                let sep = args
                    .first()
                    .cloned()
                    .map(|v| v.to_string_value())
                    .transpose()?;
                let parts: Vec<String> = match &sep {
                    Some(sep) if sep.is_empty() => {
                        return Err(PyException::new("ValueError", "пустой разделитель"));
                    }
                    Some(sep) => split_n(&s, sep, maxsplit, method == "rsplit"),
                    None => {
                        let mut parts: Vec<String> =
                            s.split_whitespace().map(|p| p.to_owned()).collect();
                        if maxsplit >= 0 && parts.len() as i64 > maxsplit + 1 {
                            let tail = parts.split_off(maxsplit as usize).join(" ");
                            parts.push(tail);
                        }
                        parts
                    }
                };
                Value::List(Rc::new(RefCell::new(
                    parts.into_iter().map(Value::str).collect(),
                )))
            }
            "splitlines" => Value::List(Rc::new(RefCell::new(s.lines().map(Value::str).collect()))),
            "replace" => {
                let old = arg_str(0)?;
                let new = arg_str(1)?;
                let count = arg_int(2, -1)?;
                if count < 0 {
                    Value::str(s.replace(&old, &new))
                } else {
                    Value::str(s.replacen(&old, &new, count as usize))
                }
            }
            "join" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                let items = self.iterate(&v)?;
                let parts: Vec<String> = items
                    .iter()
                    .map(|v| v.to_string_value())
                    .collect::<Result<_, _>>()?;
                Value::str(parts.join(&s))
            }
            "find" | "rfind" | "index" | "rindex" => {
                let needle = arg_str(0)?;
                let start = arg_int(1, 0)?.max(0) as usize;
                let end = arg_int(2, s.len() as i64)?.max(0) as usize;
                let hay = &s[start.min(s.len())..end.min(s.len())];
                let found = if method.starts_with('r') {
                    hay.rfind(&needle)
                } else {
                    hay.find(&needle)
                };
                match found {
                    Some(i) => Value::Int(i as i64 + start as i64),
                    None => {
                        if method.ends_with("index") {
                            return Err(PyException::new("ValueError", "подстрока не найдена"));
                        }
                        Value::Int(-1)
                    }
                }
            }
            "count" => {
                let needle = arg_str(0)?;
                if needle.is_empty() {
                    Value::Int(s.len() as i64 + 1)
                } else {
                    Value::Int(s.matches(&needle).count() as i64)
                }
            }
            "upper" => Value::str(s.to_uppercase()),
            "lower" => Value::str(s.to_lowercase()),
            "title" => Value::str(title_case(&s)),
            "capitalize" => {
                let mut chars = s.chars();
                match chars.next() {
                    Some(first) => Value::str(format!(
                        "{}{}",
                        first.to_uppercase(),
                        chars.as_str().to_lowercase()
                    )),
                    None => Value::str(s),
                }
            }
            "swapcase" => Value::str(
                s.chars()
                    .map(|c| {
                        if c.is_uppercase() {
                            c.to_lowercase().next().unwrap_or(c)
                        } else {
                            c.to_uppercase().next().unwrap_or(c)
                        }
                    })
                    .collect::<String>(),
            ),
            "isdigit" => Value::Bool(!s.is_empty() && s.chars().all(|c| c.is_ascii_digit())),
            "isalpha" => Value::Bool(!s.is_empty() && s.chars().all(|c| c.is_alphabetic())),
            "isalnum" => Value::Bool(!s.is_empty() && s.chars().all(|c| c.is_alphanumeric())),
            "isspace" => Value::Bool(!s.is_empty() && s.chars().all(|c| c.is_whitespace())),
            "isupper" => Value::Bool(!s.is_empty() && s.to_uppercase() == s),
            "islower" => Value::Bool(!s.is_empty() && s.to_lowercase() == s),
            "zfill" => {
                let width = arg_int(0, 0)?.max(0) as usize;
                Value::str(format!("{s:>0width$}", width = width))
            }
            "ljust" => {
                let width = arg_int(0, 0)?.max(0) as usize;
                let fill = arg_str(1).unwrap_or_else(|_| " ".to_owned());
                pad_str(&s, width, &fill, true)
            }
            "rjust" => {
                let width = arg_int(0, 0)?.max(0) as usize;
                let fill = arg_str(1).unwrap_or_else(|_| " ".to_owned());
                pad_str(&s, width, &fill, false)
            }
            "center" => {
                let width = arg_int(0, 0)?.max(0) as usize;
                let total = width.saturating_sub(s.chars().count());
                let left = total / 2;
                let mut out = " ".repeat(left);
                out.push_str(&s);
                out.push_str(&" ".repeat(total - left));
                Value::str(out)
            }
            "format" => {
                args.append(&mut kwargs.clone().into_iter().map(|(_, v)| v).collect());
                let positional: Vec<Value> = args.clone();
                let named: Vec<(String, Value)> = kwargs.clone();
                Value::str(py_format(&s, &positional, &named)?)
            }
            "encode" | "decode" => {
                return Err(PyException::unsupported_api(
                    "байтовые строки (encode/decode) недоступны в песочнице плагинов iOS",
                ));
            }
            other => {
                return Err(PyException::new(
                    "AttributeError",
                    format!("у str нет метода «{other}»"),
                ));
            }
        })
    }

    fn call_list_method(
        &mut self,
        obj: &Value,
        method: &str,
        mut args: Vec<Value>,
    ) -> Result<Value, PyException> {
        let list = match obj {
            Value::List(l) => l.clone(),
            _ => unreachable!(),
        };
        match method {
            "append" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                list.borrow_mut().push(v);
                Ok(Value::None)
            }
            "extend" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                let items = self.iterate(&v)?;
                list.borrow_mut().extend(items);
                Ok(Value::None)
            }
            "insert" => {
                let index = int_of(args.first().unwrap_or(&Value::Int(0)))?;
                let v = args.get(1).cloned().unwrap_or(Value::None);
                let len = list.borrow().len();
                let index = if index < 0 {
                    (len as i64 + index).max(0) as usize
                } else {
                    index.min(len as i64) as usize
                };
                list.borrow_mut().insert(index, v);
                Ok(Value::None)
            }
            "remove" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                let mut l = list.borrow_mut();
                let index = l.iter().position(|x| values_eq(x, &v));
                match index {
                    Some(i) => {
                        l.remove(i);
                        Ok(Value::None)
                    }
                    None => Err(PyException::new(
                        "ValueError",
                        "значение отсутствует в списке",
                    )),
                }
            }
            "pop" => {
                let index = match args.first() {
                    Some(v) => int_of(v)?,
                    None => -1,
                };
                let mut l = list.borrow_mut();
                let len = l.len() as i64;
                let real = if index < 0 { len + index } else { index };
                if real < 0 || real >= len {
                    return Err(PyException::new("IndexError", "pop из пустого списка"));
                }
                Ok(l.remove(real as usize))
            }
            "clear" => {
                list.borrow_mut().clear();
                Ok(Value::None)
            }
            "index" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                let l = list.borrow();
                l.iter()
                    .position(|x| values_eq(x, &v))
                    .map(|i| Value::Int(i as i64))
                    .ok_or_else(|| PyException::new("ValueError", "значение отсутствует в списке"))
            }
            "count" => {
                let v = args.first().cloned().unwrap_or(Value::None);
                let l = list.borrow();
                Ok(Value::Int(
                    l.iter().filter(|x| values_eq(x, &v)).count() as i64
                ))
            }
            "sort" => {
                let mut l = list.borrow_mut();
                l.sort_by(|a, b| {
                    compare(a, b)
                        .ok()
                        .flatten()
                        .map(|o| match o {
                            CmpOrder::Less => Ordering::Less,
                            CmpOrder::Equal => Ordering::Equal,
                            CmpOrder::Greater => Ordering::Greater,
                        })
                        .unwrap_or(Ordering::Equal)
                });
                drop(l);
                let _ = &mut args;
                Ok(Value::None)
            }
            "reverse" => {
                list.borrow_mut().reverse();
                Ok(Value::None)
            }
            "copy" => Ok(Value::List(Rc::new(RefCell::new(list.borrow().clone())))),
            other => Err(PyException::new(
                "AttributeError",
                format!("у list нет метода «{other}»"),
            )),
        }
    }

    fn call_dict_method(
        &mut self,
        obj: &Value,
        method: &str,
        args: Vec<Value>,
    ) -> Result<Value, PyException> {
        let dict = match obj {
            Value::Dict(d) => d.clone(),
            _ => unreachable!(),
        };
        match method {
            "get" => {
                let key = args.first().cloned().unwrap_or(Value::None);
                let default = args.get(1).cloned().unwrap_or(Value::None);
                for (k, v) in dict.borrow().iter() {
                    if dict_key_eq(k, &key) {
                        return Ok(v.clone());
                    }
                }
                Ok(default)
            }
            "keys" => Ok(Value::List(Rc::new(RefCell::new(
                dict.borrow().iter().map(|(k, _)| k.clone()).collect(),
            )))),
            "values" => Ok(Value::List(Rc::new(RefCell::new(
                dict.borrow().iter().map(|(_, v)| v.clone()).collect(),
            )))),
            "items" => Ok(Value::List(Rc::new(RefCell::new(
                dict.borrow()
                    .iter()
                    .map(|(k, v)| Value::Tuple(Rc::new(vec![k.clone(), v.clone()])))
                    .collect(),
            )))),
            "pop" => {
                let key = args.first().cloned().unwrap_or(Value::None);
                let default = args.get(1).cloned();
                let mut d = dict.borrow_mut();
                let index = d.iter().position(|(k, _)| dict_key_eq(k, &key));
                match index {
                    Some(i) => Ok(d.remove(i).1),
                    None => match default {
                        Some(v) => Ok(v),
                        None => Err(PyException::new(
                            "KeyError",
                            format!("ключ {} не найден", key.repr()),
                        )),
                    },
                }
            }
            "popitem" => {
                let mut d = dict.borrow_mut();
                d.pop()
                    .map(|(k, v)| Value::Tuple(Rc::new(vec![k, v])))
                    .ok_or_else(|| PyException::new("KeyError", "словарь пуст"))
            }
            "setdefault" => {
                let key = args.first().cloned().unwrap_or(Value::None);
                let default = args.get(1).cloned().unwrap_or(Value::None);
                for (k, v) in dict.borrow().iter() {
                    if dict_key_eq(k, &key) {
                        return Ok(v.clone());
                    }
                }
                set_dict(&dict, &key, default.clone())?;
                Ok(default)
            }
            "update" => {
                if let Some(other) = args.first() {
                    match other {
                        Value::Dict(o) => {
                            for (k, v) in o.borrow().iter() {
                                set_dict(&dict, k, v.clone())?;
                            }
                        }
                        Value::List(pairs) => {
                            for pair in pairs.borrow().iter() {
                                if let Value::Tuple(t) = pair
                                    && t.len() == 2
                                {
                                    set_dict(&dict, &t[0], t[1].clone())?;
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Ok(Value::None)
            }
            "copy" => Ok(Value::Dict(Rc::new(RefCell::new(dict.borrow().clone())))),
            "clear" => {
                dict.borrow_mut().clear();
                Ok(Value::None)
            }
            other => Err(PyException::new(
                "AttributeError",
                format!("у dict нет метода «{other}»"),
            )),
        }
    }
}

pub fn exception_class(name: &str) -> Value {
    Value::Class(Rc::new(PyClass {
        name: name.to_owned(),
        bases: Vec::new(),
        methods: HashMap::new(),
        plugin_base: false,
        exception: true,
    }))
}

fn value_is_instance_of(v: &Value, class: &str) -> bool {
    match (v, class) {
        (_, "object") => true,
        (Value::Str(_), "str") => true,
        (Value::Int(_), "int") => true,
        (Value::Bool(_), "bool") | (Value::Bool(_), "int") => true,
        (Value::Float(_), "float") => true,
        (Value::List(_), "list") => true,
        (Value::Tuple(_), "tuple") => true,
        (Value::Dict(_), "dict") => true,
        (Value::None, "NoneType") | (Value::None, "type(None)") => true,
        (Value::Instance(i), _) => {
            let mut classes: Vec<String> = vec![i.class.name.clone()];
            let mut stack = i.class.bases.clone();
            while let Some(base) = stack.pop() {
                classes.push(base.name.clone());
                stack.extend(base.bases.clone());
            }
            if class == "BasePlugin" {
                return classes.iter().any(|c| c == "BasePlugin");
            }
            classes.iter().any(|c| c == class)
        }
        (Value::Native(_), _) => class == "object",
        _ => false,
    }
}

fn title_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_alpha = false;
    for c in s.chars() {
        if c.is_alphabetic() {
            if prev_alpha {
                out.extend(c.to_lowercase());
            } else {
                out.extend(c.to_uppercase());
            }
            prev_alpha = true;
        } else {
            out.push(c);
            prev_alpha = false;
        }
    }
    out
}

fn pad_str(s: &str, width: usize, fill: &str, left: bool) -> Value {
    let len = s.chars().count();
    if len >= width {
        return Value::str(s);
    }
    let fill_char = fill.chars().next().unwrap_or(' ');
    let padding = fill_char.to_string().repeat(width - len);
    Value::str(if left {
        format!("{s}{padding}")
    } else {
        format!("{padding}{s}")
    })
}

fn split_n(s: &str, sep: &str, maxsplit: i64, from_right: bool) -> Vec<String> {
    if maxsplit < 0 {
        return s.split(sep).map(|p| p.to_owned()).collect();
    }
    if from_right {
        let parts: Vec<&str> = s.split(sep).collect();
        let keep = (maxsplit + 1) as usize;
        if parts.len() <= keep {
            return parts.into_iter().map(|p| p.to_owned()).collect();
        }
        let head = parts[..parts.len() - keep + 1].join(sep);
        let mut out = vec![head];
        out.extend(
            parts[parts.len() - keep + 1..]
                .iter()
                .map(|p| (*p).to_owned()),
        );
        out
    } else {
        let parts: Vec<&str> = s.split(sep).collect();
        let keep = (maxsplit + 1) as usize;
        if parts.len() <= keep {
            return parts.into_iter().map(|p| p.to_owned()).collect();
        }
        let mut out: Vec<String> = parts[..keep - 1].iter().map(|p| (*p).to_owned()).collect();
        out.push(parts[keep - 1..].join(sep));
        out
    }
}

/// `"Hello, {name}!"` / `"{0} и {1}"` в стиле str.format.
fn py_format(
    template: &str,
    positional: &[Value],
    named: &[(String, Value)],
) -> Result<String, PyException> {
    let mut out = String::new();
    let chars: Vec<char> = template.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '{' && chars.get(i + 1) == Some(&'{') {
            out.push('{');
            i += 2;
            continue;
        }
        if c == '}' && chars.get(i + 1) == Some(&'}') {
            out.push('}');
            i += 2;
            continue;
        }
        if c != '{' {
            out.push(c);
            i += 1;
            continue;
        }
        // Поле {…} до закрывающей скобки.
        let mut depth = 0usize;
        let mut field = String::new();
        let mut j = i + 1;
        while j < chars.len() {
            let ch = chars[j];
            match ch {
                '{' => depth += 1,
                '}' => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                _ => {}
            }
            field.push(ch);
            j += 1;
        }
        if j >= chars.len() {
            return Err(PyException::new(
                "ValueError",
                "незакрытая скобка «{» в форматной строке",
            ));
        }
        i = j + 1;
        // Отделяем форматную спецификацию после «:».
        let (key_part, _spec) = match field.find(':') {
            Some(pos) => (&field[..pos], &field[pos + 1..]),
            None => (field.as_str(), ""),
        };
        let key = key_part.trim();
        let value = if key.is_empty() {
            positional.first().cloned().unwrap_or(Value::None)
        } else if let Ok(index) = key.parse::<usize>() {
            positional.get(index).cloned().unwrap_or(Value::None)
        } else {
            named
                .iter()
                .find(|(n, _)| n == key)
                .map(|(_, v)| v.clone())
                .unwrap_or(Value::None)
        };
        out.push_str(&value.to_string_value()?);
    }
    Ok(out)
}
