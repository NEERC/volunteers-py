use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/year/{year_id}/results", get(results))
        .route("/year/{year_id}/certificates", get(certificates))
        .route("/year/{year_id}/registration-forms", get(forms))
}

fn rank(xp: f64) -> (usize, &'static str) {
    let levels = [
        (0., "Volunteer"),
        (3., "Silver Volunteer"),
        (5., "Gold Volunteer"),
        (7., "Platinum Volunteer"),
        (9., "Multi-Platinum Volunteer"),
        (11., "Sapphire Volunteer"),
        (13., "Ruby Volunteer"),
        (15., "Emerald Volunteer"),
        (17., "Diamond Volunteer"),
        (20., "Volunteer Vseya IFMO"),
    ];
    let stars = levels
        .partition_point(|(min, _)| xp >= *min)
        .saturating_sub(1);
    (stars, levels[stars].1)
}

fn number(v: &Value) -> f64 {
    v.as_f64().unwrap_or_default()
}

fn attended(attendance: &Value) -> bool {
    matches!(text(attendance), "yes" | "late")
}

fn weight(attendance: &Value) -> f64 {
    match text(attendance) {
        "yes" => 1.,
        "late" => 0.5,
        "no" => -1.,
        _ => 0.,
    }
}

fn xp(year: &Value) -> (f64, Vec<String>) {
    let mut notes = vec![];
    let mut sum = 0.;
    let denominator = number(&year["denominator"]);
    if denominator == 0. {
        notes.push("No mandatory days".into())
    } else {
        for d in items(&year["assignments"])
            .iter()
            .filter(|d| d["mandatory"] == true)
        {
            let name = text(&d["day_name"]);
            if !attended(&d["attendance"]) {
                notes.push(format!(
                    "Day {name} attendance is Attendance.{}, skipping",
                    text(&d["attendance"]).to_uppercase()
                ));
                continue;
            }
            let score = number(&d["score"]);
            let factor = number(&d["position"]["score"]);
            sum += score * factor;
            notes.push(format!(
                "{score:?} (Day {name}) * {factor:?} ({}) = {:?}",
                text(&d["position"]["name"]),
                score * factor
            ));
        }
        notes.push(format!(
            "{sum:?} / {denominator:?} = {:?}",
            sum / denominator
        ));
        sum /= denominator;
    }
    // Round the binary float to two decimal places before adding extra experience.
    let rounded = format!("{sum:.2}").parse::<f64>().unwrap();
    let extra = number(&year["extra"]);
    let mut total = rounded + extra;
    notes.extend([
        format!("Rounded to: {rounded:?}"),
        format!("Extra experience: {extra:?}"),
        format!("Total experience: {total:?}"),
    ]);
    if total.ceil() - total < 0.2 {
        total = total.ceil();
        notes.push(format!("Encouraged rounding up to: {total}"))
    }
    (total, notes)
}

fn experience(year: &Value) -> Value {
    let mut positions = vec![];
    let mut stats = json!({});
    let mut comments = vec![];
    for d in items(&year["assignments"]) {
        let role = &d["position"]["name"];
        if !positions.contains(&role) {
            positions.push(role)
        }
        let k = text(&d["attendance"]);
        stats[k] = json!(stats[k].as_u64().unwrap_or_default() + 1);
        for s in items(&d["assessments"]) {
            comments.push(format!(
                "{:?}: {}",
                number(&s["value"]),
                text(&s["comment"])
            ))
        }
    }
    json!({
        "year_name": year["year_name"],
        "positions": positions,
        "attendance_stats": stats,
        "assessments": comments
    })
}

pub async fn registrations(app: &App, year_id: i32, through_year: bool) -> Result<Vec<Value>> {
    let sql = format!(
        "
            SELECT to_jsonb(u) || jsonb_build_object('form_id', f.id, 'user_id', u.id,
                'created_at', f.created_at, 'updated_at', f.updated_at, 'cancelled', f.cancelled,
                'extras', f.extra_fields,
                'desired_positions', ARRAY(SELECT to_jsonb(p) || jsonb_build_object('position_id', p.id)
                FROM positions p
                JOIN application_form_position_association af ON af.position_id = p.id
                WHERE af.form_id = f.id
                ORDER BY p.id), 'history', ARRAY(SELECT jsonb_build_object('year_id', y.id,
                    'year_name', y.year_name, 'denominator', (SELECT sum(score)
                FROM days
                WHERE year_id = y.id AND mandatory), 'extra', (SELECT value
                FROM extra_experiences
                WHERE application_form_id = prev.id
                LIMIT 1), 'assignments', ARRAY(SELECT jsonb_build_object('day_id', d.id,
                    'day_name', d.name, 'score', d.score, 'mandatory', d.mandatory,
                    'position', to_jsonb(p) || jsonb_build_object('position_id', p.id),
                    'attendance', lower(ud.attendance::text), 'assessments', {})
                FROM user_days ud
                JOIN days d ON d.id = ud.day_id
                JOIN positions p ON p.id = ud.position_id
                WHERE ud.application_form_id = prev.id
                ORDER BY d.id))
            FROM application_forms prev
            JOIN years y ON y.id = prev.year_id
            WHERE prev.user_id = u.id AND (NOT $2 OR y.id <= $1)
            ORDER BY y.id))
            FROM application_forms f
            JOIN users u ON u.id = f.user_id
            WHERE f.year_id = $1
            ORDER BY u.id
        ",
        assignments::ASSESSMENTS
    );
    let mut rows: Vec<Value> = query_scalar(&sql)
        .bind(year_id)
        .bind(through_year)
        .fetch_all(&app.db)
        .await?;
    for r in &mut rows {
        let fields = calendar::extras(&r["extras"]);
        let history = r["history"].take();
        let years = items(&history);
        let mut previous = 0.;
        let mut current = 0.;
        let mut notes = vec![];
        for (i, year) in years.iter().enumerate() {
            let (value, explanation) = xp(year);
            let mut name = text(&year["year_name"]).to_owned();
            if i + 1 == years.len() {
                current = value;
                name = format!("Current year: {name}")
            } else {
                previous += value
            }
            notes.push((name, explanation));
        }
        let (stars, name) = rank(previous + current);
        let obj = r.as_object_mut().unwrap();
        obj.remove("history");
        obj.remove("extras");
        obj.extend(fields.as_object().unwrap().clone());
        r["experience"] = Value::Array(
            years
                .iter()
                .filter(|h| !items(&h["assignments"]).is_empty())
                .map(experience)
                .collect(),
        );
        r["previous_year_xp"] = json!(previous);
        r["current_year_xp"] = json!(current);
        r["xp"] = json!(previous + current);
        r["rank"] = json!(name);
        r["rank_stars_count"] = json!(stars);
        if through_year {
            r["experience_explanation"] = json!(notes);
            r["assignments"] = years.last().unwrap()["assignments"].clone();
        }
    }
    Ok(rows)
}

async fn forms(State(app): State<App>, Path(year_id): Path<i32>) -> Result {
    ok(json!({"forms": registrations(&app,year_id,false).await?}))
}

async fn standings(app: &App, year_id: i32, mandatory_only: bool) -> Result<Vec<Value>> {
    let days: Vec<i32> = query_scalar("SELECT id FROM days WHERE year_id=$1 ORDER BY id")
        .bind(year_id)
        .fetch_all(&app.db)
        .await?;
    let mut rows = vec![];
    for r in registrations(app, year_id, true).await? {
        let assignments = items(&r["assignments"]);
        if r["is_admin"] == true
            || !assignments
                .iter()
                .any(|d| attended(&d["attendance"]) && (!mandatory_only || d["mandatory"] == true))
        {
            continue;
        }
        let mut row = pick(
            &r,
            "user_id first_name_ru last_name_ru patronymic_ru first_name_en last_name_en rank rank_stars_count experience_explanation",
        );
        let mut roles = vec![];
        let mut scores = vec![];
        let mut total = 0.;
        for d in assignments {
            if !roles.contains(&d["position"]) {
                roles.push(d["position"].clone())
            }
            for s in items(&d["assessments"]) {
                scores.push(s.clone());
                total += number(&s["value"])
            }
        }
        let mut attendance = vec![];
        for day in &days {
            let value = assignments
                .iter()
                .find(|d| d["day_id"] == *day)
                .map(|d| &d["attendance"])
                .unwrap_or(&Value::Null);
            total += weight(value);
            attendance.push(json!({"day_id": day, "attendance": value}));
        }
        row["experience"] = r["xp"].clone();
        row["experience_this_year"] = r["current_year_xp"].clone();
        row["positions"] = Value::Array(roles);
        row["assessments"] = Value::Array(scores);
        row["total_assessment"] = json!(total);
        row["attendance"] = Value::Array(attendance);
        rows.push(row);
    }
    rows.sort_by(|left, right| {
        ["rank_stars_count", "total_assessment", "experience"]
            .iter()
            .map(|k| number(&right[k]).total_cmp(&number(&left[k])))
            .find(|o| !o.is_eq())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(rows)
}

async fn results(State(app): State<App>, Path(year_id): Path<i32>) -> Result {
    ok(json!({"results": standings(&app,year_id,false).await?}))
}

async fn certificates(State(app): State<App>, Path(year_id): Path<i32>) -> Result<Html<String>> {
    let year: String = query_scalar("SELECT year_name FROM years WHERE id=$1")
        .bind(year_id)
        .fetch_one(&app.db)
        .await?;
    let mut cards = vec![];
    for r in standings(&app, year_id, true).await? {
        let name = format!("{} {}", text(&r["last_name_en"]), text(&r["first_name_en"]));
        cards.push(json!({
            "full_name": name,
            "rank_display": text(&r["rank"]).replace("IFMO","Ifmo")
        }));
    }
    let svg = format!(
        "data:image/svg+xml;base64,{}",
        STANDARD.encode(include_bytes!("../../volunteers/static/Certificates.svg"))
    );
    let mut env = minijinja::Environment::new();
    env.add_template(
        "certificates.html",
        include_str!("../../volunteers/templates/certificates.html"),
    )
    .map_err(internal)?;
    let html = env
        .get_template("certificates.html")
        .map_err(internal)?
        .render(json!({"certificates": cards, "year_name": year, "svg_data_uri": svg}))
        .map_err(internal)?;
    Ok(Html(html))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thresholds() {
        assert_eq!(rank(2.99).0, 0);
        assert_eq!(rank(3.).0, 1);
        assert_eq!(rank(20.).1, "Volunteer Vseya IFMO")
    }
    #[test]
    fn late_gets_full_xp_but_half_a_point() {
        let year = json!({
            "denominator": 4,
            "assignments": [
                {"mandatory": true, "attendance": "late", "score": 2, "position": {"score": 1.5}},
                {"mandatory": false, "attendance": "yes", "score": 10, "position": {"score": 1}}
            ]
        });
        assert_eq!(xp(&year).0, 0.75);
        assert_eq!(weight(&json!("late")), 0.5);
    }
    #[test]
    fn extra_without_days() {
        assert_eq!(xp(&json!({"extra": 0.81})).0, 1.);
        assert_eq!(xp(&json!({"extra": 0.79})).0, 0.79)
    }
}
