//! Bounded source syntax and binding shared by capture, current queries and history.
use super::*;
pub(super) struct ParameterSyntax<'a> {
    pub name: Node<'a>,
    pub kind: ParameterKind,
    pub default: Option<Node<'a>>,
}
fn children(n: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = n.walk();
    n.named_children(&mut cursor)
        .filter(|n| n.kind() != "comment")
        .collect()
}
fn immutable_default(n: Node, source: &str) -> bool {
    match n.kind() {
        "integer" | "float" | "true" | "false" | "none" => true,
        "string" => !children(n).iter().any(|c| c.kind() == "interpolation"),
        "unary_operator" => {
            let parts = children(n);
            parts.len() == 1
                && matches!(parts[0].kind(), "integer" | "float")
                && matches!(text(n, source).trim_start().chars().next(), Some('+' | '-'))
        }
        _ => false,
    }
}
pub(super) fn parameters<'a>(
    node: Node<'a>,
    source: &str,
) -> std::result::Result<Vec<ParameterSyntax<'a>>, String> {
    let mut out: Vec<ParameterSyntax<'a>> = Vec::new();
    let (mut keyword_only, mut slash, mut bare_star, mut var_keyword, mut default_seen) =
        (false, false, false, false, false);
    let mut names = BTreeSet::new();
    for p in children(node) {
        if var_keyword {
            return Err("parameter_after_kwargs_unverified".into());
        }
        match p.kind() {
            "positional_separator" => {
                if slash || keyword_only || out.is_empty() {
                    return Err("parameter_separator_unverified".into());
                }
                slash = true;
                for parameter in &mut out {
                    parameter.kind = ParameterKind::PositionalOnly;
                }
                continue;
            }
            "keyword_separator" => {
                if keyword_only {
                    return Err("parameter_separator_unverified".into());
                }
                keyword_only = true;
                bare_star = true;
                continue;
            }
            _ => {}
        }
        if out.len() >= 256 {
            return Err("parameter_budget_exhausted".into());
        }
        let (name, default, kind) = match p.kind() {
            "identifier" => (
                p,
                None,
                if keyword_only {
                    ParameterKind::KeywordOnly
                } else {
                    ParameterKind::PositionalOrKeyword
                },
            ),
            "default_parameter" => {
                let value = p
                    .child_by_field_name("value")
                    .ok_or("default_value_missing")?;
                if !immutable_default(value, source) {
                    return Err("effectful_or_mutable_default_unverified".into());
                }
                (
                    p.child_by_field_name("name")
                        .ok_or("parameter_name_missing")?,
                    Some(value),
                    if keyword_only {
                        ParameterKind::KeywordOnly
                    } else {
                        ParameterKind::PositionalOrKeyword
                    },
                )
            }
            "list_splat_pattern" | "dictionary_splat_pattern" => {
                let parts = children(p);
                if parts.len() != 1 || p.kind() == "list_splat_pattern" && keyword_only {
                    return Err("variadic_parameter_unverified".into());
                }
                keyword_only = true;
                var_keyword = p.kind() == "dictionary_splat_pattern";
                (
                    parts[0],
                    None,
                    if var_keyword {
                        ParameterKind::VarKwargs
                    } else {
                        ParameterKind::VarArgs
                    },
                )
            }
            _ => return Err("parameter_form_unverified".into()),
        };
        if name.kind() != "identifier" || !names.insert(binding_name(text(name, source))) {
            return Err("parameter_name_unverified".into());
        }
        if kind == ParameterKind::PositionalOrKeyword {
            if default_seen && default.is_none() {
                return Err("required_after_default_unverified".into());
            }
            default_seen |= default.is_some();
        }
        out.push(ParameterSyntax {
            name,
            default,
            kind,
        });
    }
    if bare_star && !out.iter().any(|p| p.kind == ParameterKind::KeywordOnly) {
        return Err("empty_keyword_separator_unverified".into());
    }
    Ok(out)
}
pub(super) struct ExpandedArguments<'a> {
    pub values: Vec<(Node<'a>, Option<String>, ArgumentMode)>,
    pub spread: bool,
}
pub(super) fn expand<'a>(
    args: Node<'a>,
    source: &str,
    mut spend: impl FnMut() -> std::result::Result<(), String>,
) -> std::result::Result<ExpandedArguments<'a>, String> {
    let mut out = ExpandedArguments {
        values: Vec::new(),
        spread: false,
    };
    let mut keyword_seen = false;
    let mut names = BTreeSet::new();
    for arg in children(args) {
        spend()?;
        let mut values = Vec::new();
        let mut mode = ArgumentMode::Value;
        match arg.kind() {
            "keyword_argument" => {
                keyword_seen = true;
                let name = arg
                    .child_by_field_name("name")
                    .ok_or("keyword_name_missing")?;
                if name.kind() != "identifier" {
                    return Err("keyword_name_unverified".into());
                }
                values.push((
                    arg.child_by_field_name("value")
                        .ok_or("keyword_value_missing")?,
                    Some(binding_name(text(name, source))),
                ));
            }
            "list_splat" => {
                if keyword_seen {
                    return Err("starred_after_keyword_unverified".into());
                }
                out.spread = true;
                let parts = children(arg);
                if parts.len() == 1 && parts[0].kind() == "identifier" {
                    mode = ArgumentMode::Star;
                    values.push((parts[0], None));
                } else {
                    if parts.len() != 1 || !matches!(parts[0].kind(), "tuple" | "list") {
                        return Err("dynamic_positional_spread_unverified".into());
                    }
                    for value in children(parts[0]) {
                        spend()?;
                        if values.len() >= 256
                            || matches!(value.kind(), "list_splat" | "dictionary_splat")
                        {
                            return Err("spread_shape_or_budget_unverified".into());
                        }
                        values.push((value, None));
                    }
                }
            }
            "dictionary_splat" => {
                keyword_seen = true;
                out.spread = true;
                let parts = children(arg);
                if parts.len() == 1 && parts[0].kind() == "identifier" {
                    mode = ArgumentMode::KwStar;
                    values.push((parts[0], None));
                } else {
                    if parts.len() != 1 || parts[0].kind() != "dictionary" {
                        return Err("dynamic_keyword_spread_unverified".into());
                    }
                    for pair in children(parts[0]) {
                        spend()?;
                        if pair.kind() != "pair" || values.len() >= 256 {
                            return Err("spread_shape_or_budget_unverified".into());
                        }
                        let key = pair
                            .child_by_field_name("key")
                            .ok_or("spread_key_missing")?;
                        let raw = text(key, source).as_bytes();
                        // No escape/encoding guesses; these are exact ASCII string keys.
                        if key.kind() != "string"
                            || raw.len() < 3
                            || !matches!(raw[0], b'\'' | b'"')
                            || raw.last() != Some(&raw[0])
                        {
                            return Err("spread_key_unverified".into());
                        }
                        let name = &raw[1..raw.len() - 1];
                        if !name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_')
                            || !(name[0].is_ascii_alphabetic() || name[0] == b'_')
                        {
                            return Err("spread_key_unverified".into());
                        }
                        values.push((
                            pair.child_by_field_name("value")
                                .ok_or("spread_value_missing")?,
                            Some(String::from_utf8(name.to_vec()).unwrap()),
                        ));
                    }
                }
            }
            "generator_expression" => return Err("generator_argument_unverified".into()),
            _ => {
                if keyword_seen {
                    return Err("positional_after_keyword_unverified".into());
                }
                values.push((arg, None));
            }
        }
        for (value, name) in values {
            if out.values.len() >= 256 {
                return Err("argument_budget_exhausted".into());
            }
            if let Some(name) = &name {
                if !names.insert(name.clone()) {
                    return Err("duplicate_keyword_argument".into());
                }
            }
            out.values.push((value, name, mode));
        }
    }
    Ok(out)
}
pub(super) fn bind<'a>(
    call: &'a Call,
    target: &'a Function,
) -> Option<Vec<(&'a String, &'a String, &'static str)>> {
    let contracts = target.parameter_bindings.as_ref()?;
    if contracts.len() != target.parameters.len()
        || contracts.len() > 256
        || call.arguments.len() > 256
    {
        return None;
    }
    let nodes: BTreeMap<_, _> = target.nodes.iter().map(|n| (&n.id, n)).collect();
    let mut positional = Vec::new();
    let mut named = BTreeMap::new();
    let (mut varargs, mut kwargs) = (None, None);
    for (p, id) in contracts.iter().zip(&target.parameters) {
        if &p.parameter != id {
            return None;
        }
        let node = nodes.get(id)?;
        match p.kind {
            ParameterKind::PositionalOnly => positional.push(p),
            ParameterKind::PositionalOrKeyword => {
                positional.push(p);
                named.insert(node.binding_name.as_deref()?, p);
            }
            ParameterKind::KeywordOnly => {
                named.insert(node.binding_name.as_deref()?, p);
            }
            ParameterKind::VarArgs => {
                if varargs.replace(p).is_some() {
                    return None;
                }
            }
            ParameterKind::VarKwargs => {
                if kwargs.replace(p).is_some() {
                    return None;
                }
            }
        }
    }
    let names = call.argument_names.as_ref()?;
    if !names.is_empty() && names.len() != call.arguments.len() {
        return None;
    }
    let modes = call.argument_modes.as_deref();
    if modes.is_some_and(|m| m.len() != call.arguments.len()) {
        return None;
    }
    let mut dynamic_keywords = false;
    let mut used = BTreeSet::new();
    let mut seen_names = BTreeSet::new();
    let mut position = 0;
    let mut keyword_seen = false;
    let mut pairs = Vec::new();
    for (index, argument) in call.arguments.iter().enumerate() {
        let name = names.get(index).and_then(Option::as_deref);
        let mode = modes
            .and_then(|m| m.get(index))
            .copied()
            .unwrap_or(ArgumentMode::Value);
        if mode != ArgumentMode::Value {
            if name.is_some() {
                return None;
            }
            let parameter = match mode {
                ArgumentMode::Star => {
                    if keyword_seen || position < positional.len() {
                        return None;
                    }
                    varargs?
                }
                ArgumentMode::KwStar => {
                    keyword_seen = true;
                    dynamic_keywords = true;
                    kwargs?
                }
                ArgumentMode::Value => unreachable!(),
            };
            used.insert(parameter.parameter.as_str());
            pairs.push((argument, &parameter.parameter, "dynamic_variadic_argument"));
            continue;
        }
        let parameter = if let Some(name) = name {
            keyword_seen = true;
            if !seen_names.insert(name) {
                return None;
            }
            named.get(name).copied().or(kwargs)?
        } else {
            if keyword_seen {
                return None;
            }
            let p = positional.get(position).copied().or(varargs)?;
            position += 1;
            p
        };
        let pack = matches!(
            parameter.kind,
            ParameterKind::VarArgs | ParameterKind::VarKwargs
        );
        if !pack && !used.insert(parameter.parameter.as_str()) {
            return None;
        }
        used.insert(parameter.parameter.as_str());
        pairs.push((
            argument,
            &parameter.parameter,
            if pack {
                "variadic_argument"
            } else {
                "call_argument"
            },
        ));
    }
    if dynamic_keywords && named.values().any(|p| !used.contains(p.parameter.as_str())) {
        return None;
    }
    for p in contracts {
        if !used.contains(p.parameter.as_str()) {
            if matches!(p.kind, ParameterKind::VarArgs | ParameterKind::VarKwargs) {
                pairs.push((
                    p.empty_pack.as_ref()?,
                    &p.parameter,
                    "empty_variadic_argument",
                ));
            } else {
                pairs.push((p.default.as_ref()?, &p.parameter, "default_argument"));
            }
        }
    }
    Some(pairs)
}
