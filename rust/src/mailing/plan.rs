use super::*;
use minijinja::{AutoEscape, Environment, UndefinedBehavior};

fn engine() -> Environment<'static> {
    let mut e = Environment::new();
    e.set_undefined_behavior(UndefinedBehavior::Strict);
    e.set_fuel(Some(25000));
    e.set_auto_escape_callback(|name| {
        if name.ends_with(".html") {
            AutoEscape::Html
        } else {
            AutoEscape::None
        }
    });
    e
}

fn uses_assignment(names: std::collections::HashSet<String>) -> bool {
    ["assignment", "day", "position", "hall"]
        .iter()
        .any(|k| names.contains(*k))
}

fn matches(f: &Value, r: &Value) -> bool {
    for (list, key) in [
        ("day_ids", "day_id"),
        ("position_ids", "position_id"),
        ("attendance", "attendance"),
    ] {
        let options = items(&f[list]);
        if !options.is_empty() && !options.contains(&r[key]) {
            return false;
        }
    }
    let halls = items(&f["hall_ids"]);
    let none = f["no_hall"] == true;
    (halls.is_empty() && !none) || (none && r["hall_id"].is_null()) || halls.contains(&r["hall_id"])
}

pub struct Delivery {
    pub form: Value,
    pub assignment: Value,
    pub chat: Option<i64>,
    pub context: Value,
}

pub struct Plan {
    pub summary: Value,
    pub deliveries: Vec<Delivery>,
}

pub async fn build(db: &mut PgConnection, year_id: i32, draft: &Value) -> Result<Plan> {
    let env = engine();
    let f = &draft["filter"];
    let expression = text(&f["expression"]).trim();
    let expr = if expression.is_empty() {
        None
    } else {
        Some(env.compile_expression(expression).map_err(bad)?)
    };
    let per_assignment = expr
        .as_ref()
        .is_some_and(|e| uses_assignment(e.undeclared_variables(false)));
    let evaluate = |context: &Value| -> Result<bool> {
        match &expr {
            Some(e) => Ok(e.eval(context).map_err(bad)?.is_true()),
            None => Ok(true),
        }
    };
    let filtered = per_assignment
        || f["no_hall"] == true
        || ["day_ids", "position_ids", "hall_ids", "attendance"]
            .iter()
            .any(|k| !items(&f[k]).is_empty());
    let with_assignment = std::iter::once(&draft["template"])
        .chain(
            items(&draft["buttons"])
                .iter()
                .flat_map(|b| [&b["text"], &b["url"]]),
        )
        .any(|s| {
            env.template_from_str(text(s))
                .is_ok_and(|t| uses_assignment(t.undeclared_variables(false)))
        });
    let year: Value = query_scalar(
        "
            SELECT jsonb_build_object('id', id, 'year_name', year_name)
            FROM years
            WHERE id = $1
        ",
    )
    .bind(year_id)
    .fetch_one(&mut *db)
    .await?;
    let forms: Vec<Value> = query_scalar(
        "
            SELECT jsonb_build_object('form_id', f.id, 'user_id', f.user_id,
                'cancelled', f.cancelled,
                'name', concat_ws(' ', u.last_name_ru, u.first_name_ru, nullif(u.patronymic_ru, '')),
                'telegram_username', u.telegram_username, 'user', to_jsonb(u),
                'extras', f.extra_fields, 'chat', i.subject,
                'assignments', ARRAY(SELECT jsonb_build_object('user_day_id', ud.id,
                'day_id', d.id, 'day_name', d.name, 'day_published', d.assignment_published,
                'position_id', p.id, 'position_name', p.name, 'hall_id', h.id,
                'hall_name', h.name, 'attendance', lower(ud.attendance::text),
                'day', to_jsonb(d), 'position', to_jsonb(p), 'hall', to_jsonb(h),
                'information', ud.information)
            FROM user_days ud
            JOIN days d ON d.id = ud.day_id
            JOIN positions p ON p.id = ud.position_id
            LEFT JOIN halls h ON h.id = ud.hall_id
            WHERE ud.application_form_id = f.id
            ORDER BY d.id, ud.id))
            FROM application_forms f
            JOIN users u ON u.id = f.user_id
            LEFT JOIN user_identities i ON i.user_id = u.id AND i.provider = 'telegram'
            WHERE f.year_id = $1
            ORDER BY u.last_name_ru, u.first_name_ru, f.id
        ",
    )
    .bind(year_id)
    .fetch_all(db)
    .await?;
    let mut deliveries = vec![];
    let mut recipients = vec![];
    let mut unpublished = false;
    let mut messages = 0;
    let mut skipped = 0;
    for form in forms {
        let extras = calendar::extras(&form["extras"]);
        let ctx = json!({
            "year": year,
            "user": pick(&form["user"],"first_name_ru last_name_ru patronymic_ru first_name_en last_name_en telegram_username phone email"),
            "form": {"extra_fields":form["extras"],"itmo_group":extras["itmo_group"],"needs_invitation":extras["needs_invitation"]}
        });
        if !per_assignment && !evaluate(&ctx)? {
            continue;
        }
        let mut selected = vec![];
        let mut units = vec![];
        if filtered {
            for row in items(&form["assignments"]) {
                if !matches(f, row) {
                    continue;
                }
                let mut full = ctx.clone();
                for key in ["day", "position", "hall"] {
                    full[key] = row[key].clone()
                }
                full["assignment"] = pick(row, "day position hall attendance information");
                if per_assignment && !evaluate(&full)? {
                    continue;
                }
                selected.push(pick(row,"user_day_id day_id day_name day_published position_id position_name hall_id hall_name attendance"));
                if with_assignment && (units.is_empty() || draft["assignment_mode"] == "all") {
                    units.push((row.clone(), full))
                }
            }
            if selected.is_empty() {
                continue;
            }
        }
        if units.is_empty() {
            units.push((Value::Null, ctx))
        }
        let chat = text(&form["chat"]).parse::<i64>().ok();
        let excluded = items(&draft["excluded_form_ids"]).contains(&form["form_id"]);
        let mut recipient = pick(&form, "form_id user_id cancelled name telegram_username");
        recipient["has_telegram"] = json!(chat.is_some());
        recipient["excluded"] = json!(excluded);
        recipient["assignments"] = Value::Array(selected);
        recipient["message_user_day_ids"] = Value::Array(
            units
                .iter()
                .map(|(r, _)| r["user_day_id"].clone())
                .collect(),
        );
        for (assignment, context) in units {
            if !excluded {
                unpublished |= assignment["day_published"] == false;
                if chat.is_some() {
                    messages += 1
                } else {
                    skipped += 1
                }
            }
            deliveries.push(Delivery {
                form: pick(
                    &recipient,
                    "form_id user_id name telegram_username excluded",
                ),
                assignment,
                chat,
                context,
            });
        }
        recipients.push(recipient);
    }
    Ok(Plan {
        deliveries,
        summary: json!({
            "recipients": recipients,
            "uses_assignment": with_assignment,
            "has_unpublished_days": unpublished,
            "messages": messages,
            "skipped_messages": skipped
        }),
    })
}

pub fn render(draft: &Value, ctx: &Value, attachments: &Value) -> Value {
    let env = engine();
    let mut errors = vec![];
    let mut field = |source: &Value, key: &str, index: Option<usize>| {
        let name = if index.is_none() {
            "message.html"
        } else {
            "button"
        };
        // Monaco can submit CRLF. Jinja normalizes the source before interpolation.
        let normalized = text(source).replace("\r\n", "\n").replace('\r', "\n");
        let result = env.render_named_str(name, &normalized, ctx);
        let line = result.as_ref().err().and_then(|e| e.line());
        let (out, err) = match result {
            Err(e) => (String::new(), Some(e.to_string())),
            Ok(s) if s.trim().is_empty() => (s, Some("Empty field".to_owned())),
            Ok(s)
                if key == "button_url"
                    && !reqwest::Url::parse(&s)
                        .is_ok_and(|url| matches!(url.scheme(), "https" | "http" | "tg")) =>
            {
                (s, Some("Invalid URL".into()))
            }
            Ok(s)
                if key == "text"
                    && s.encode_utf16().count()
                        > if items(attachments).is_empty() {
                            4096
                        } else {
                            1024
                        } =>
            {
                (s, Some("Message too long".into()))
            }
            Ok(s) => (s, None),
        };
        if let Some(message) = err {
            errors.push(json!({"field": key, "button": index, "line": line, "message": message}))
        }
        out
    };
    let body = field(&draft["template"], "text", None);
    let mut buttons = vec![];
    for (i, b) in items(&draft["buttons"]).iter().enumerate() {
        buttons.push(json!({
            "text": field(&b["text"],"button_text",Some(i)),
            "url": field(&b["url"],"button_url",Some(i))
        }));
    }
    json!({"text": body, "buttons": buttons, "errors": errors, "attachments": attachments})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalize_template_newlines() {
        let draft = json!({"template": "one\r\ntwo\rthree"});
        assert_eq!(
            render(&draft, &Value::Null, &Value::Null)["text"],
            "one\ntwo\nthree"
        );
    }

    #[test]
    fn hall_filter() {
        let f = json!({"day_ids": [1], "hall_ids": [3], "no_hall": true});
        assert!(matches(&f, &json!({"day_id": 1, "hall_id": null})));
        assert!(!matches(&f, &json!({"day_id": 2, "hall_id": 3})));
        assert!(!matches(&f, &json!({"day_id": 1, "hall_id": 4})));
    }
    #[test]
    fn escape_and_fail_closed() {
        let d = json!({"template": "Hi <b>{{ user.name }}</b>"});
        assert_eq!(
            render(&d, &json!({"user": {"name":"A&B"}}), &Value::Null)["text"],
            "Hi <b>A&amp;B</b>"
        );
        assert!(!items(&render(&d, &Value::Null, &Value::Null)["errors"]).is_empty());
    }
}
