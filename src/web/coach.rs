//! `/coach`: what the AI coach wrote (journal of messages and memos), the
//! athlete's goals (events) and the FTP suggestions waiting for a decision.
//! The dashboard shows a pending FTP proposal as a card (`pending_ftp_card`);
//! accepting it is the only way an agent's suggestion changes the FTP.

use super::{escape_html, layout, AppState};
use axum::extract::{Form, Path, Query, State};
use axum::response::{Html, Redirect};
use serde::Deserialize;
use sqlx::SqlitePool;

const JOURNAL_SHOWN: i64 = 60;

pub(super) const CSS: &str = r#"
.ftp-card { margin: 0 0 1.2rem; border-left: 4px solid var(--accent); }
.ftp-card p { margin: .2rem 0; }
.ftp-actions { display: flex; gap: .5rem; margin-top: .7rem; flex-wrap: wrap; }
.ftp-actions form { margin: 0; }
.inline-form { display: flex; gap: .6rem; flex-wrap: wrap; align-items: flex-end; margin-top: 1rem; }
.inline-form label { display: flex; flex-direction: column; gap: .2rem; font-size: .8rem; color: var(--text-muted); }
.inline-form input[type=text] { min-width: 14rem; }
.journal-list { list-style: none; margin: 0; padding: 0; }
.journal-list li { padding: .7rem 0; border-bottom: 1px solid var(--border); }
.journal-list li:last-child { border-bottom: 0; }
.journal-meta { display: flex; gap: .6rem; align-items: center; font-size: .8rem; color: var(--text-muted); margin-bottom: .25rem; }
.journal-list p { margin: 0; white-space: pre-wrap; }
.prio { font-weight: 700; }
.seg-del-cell { width: 1%; white-space: nowrap; text-align: right; }
.seg-del-cell form { margin: 0; }
.seg-del { background: none; color: inherit; border: 1px solid transparent; padding: .15rem .4rem; font-size: 1rem; line-height: 1; cursor: pointer; opacity: .55; }
.seg-del:hover { opacity: 1; border-color: var(--danger-border); background: var(--danger-soft); }
"#;

/// Where an accept / reject form came from (and goes back to).
fn back_target(raw: &str) -> &'static str {
    if raw == "/coach" { "/coach" } else { "/" }
}

fn ftp_forms(id: i64, back: &str) -> String {
    format!(
        r#"<div class="ftp-actions"><form method="post" action="/coach/ftp/{id}/accept"><input type="hidden" name="back" value="{back}"><button type="submit" onclick="return confirm('Appliquer ce FTP ? TSS, IF et zones de tout l\'historique seront recalculés.')">Appliquer</button></form><form method="post" action="/coach/ftp/{id}/reject"><input type="hidden" name="back" value="{back}"><button type="submit" class="secondary">Refuser</button></form></div>"#
    )
}

type Proposal = (i64, i64, i64, String, Option<String>, String);

async fn pending_proposal(pool: &SqlitePool) -> Option<Proposal> {
    sqlx::query_as(
        "SELECT id, ftp_watts, previous_ftp, rationale, author, created_at FROM ftp_proposals \
         WHERE status = 'proposed' ORDER BY id DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await
    .unwrap_or(None)
}

fn proposal_body(p: &Proposal) -> String {
    let (_, ftp, previous, rationale, author, _) = p;
    let by = author.as_deref().map(|a| format!(" par {}", escape_html(a))).unwrap_or_default();
    format!(
        "<p><strong>FTP proposé{by} : {ftp} W</strong> <span class=\"hint\">(actuel : {previous} W)</span></p><p>{}</p>",
        escape_html(rationale).replace('\n', "<br>"),
    )
}

/// Dashboard card for the pending FTP proposal, or nothing.
pub(super) async fn pending_ftp_card(pool: &SqlitePool) -> String {
    let Some(p) = pending_proposal(pool).await else { return String::new() };
    format!(r#"<section class="ftp-card">{}{}</section>"#, proposal_body(&p), ftp_forms(p.0, "/"))
}

#[derive(Deserialize)]
pub struct BackForm {
    #[serde(default)]
    back: String,
}

/// `POST /coach/ftp/{id}/accept` — applies the proposed FTP and recomputes the history.
pub async fn ftp_accept(State(state): State<AppState>, Path(id): Path<i64>, Form(f): Form<BackForm>) -> Redirect {
    let pending: Option<i64> =
        sqlx::query_scalar("SELECT ftp_watts FROM ftp_proposals WHERE id = ? AND status = 'proposed'")
            .bind(id)
            .fetch_optional(&state.pool)
            .await
            .unwrap_or(None);
    if let Some(ftp) = pending {
        let claimed = sqlx::query(
            "UPDATE ftp_proposals SET status = 'accepted', decided_at = datetime('now') WHERE id = ? AND status = 'proposed'",
        )
        .bind(id)
        .execute(&state.pool)
        .await
        .map(|r| r.rows_affected() > 0)
        .unwrap_or(false);
        if claimed {
            let _ = sqlx::query("UPDATE athlete_config SET ftp_watts = ?, updated_at = datetime('now') WHERE id = 1")
                .bind(ftp)
                .execute(&state.pool)
                .await;
            let _ = crate::metrics::run(&state.pool).await;
        }
    }
    Redirect::to(back_target(&f.back))
}

/// `POST /coach/ftp/{id}/reject`
pub async fn ftp_reject(State(state): State<AppState>, Path(id): Path<i64>, Form(f): Form<BackForm>) -> Redirect {
    let _ = sqlx::query(
        "UPDATE ftp_proposals SET status = 'rejected', decided_at = datetime('now') WHERE id = ? AND status = 'proposed'",
    )
    .bind(id)
    .execute(&state.pool)
    .await;
    Redirect::to(back_target(&f.back))
}

#[derive(Deserialize)]
pub struct EventForm {
    date: String,
    name: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    priority: String,
    #[serde(default)]
    notes: String,
}

/// `POST /coach/events` — adds a goal; invalid input is ignored (the form has `required` / selects).
pub async fn event_create(State(state): State<AppState>, Form(f): Form<EventForm>) -> Redirect {
    let name = f.name.trim().chars().take(100).collect::<String>();
    let kind = if ["course", "cyclosportive", "voyage", "test", "autre"].contains(&f.kind.as_str()) { f.kind.as_str() } else { "course" };
    let priority = if ["A", "B", "C"].contains(&f.priority.as_str()) { f.priority.as_str() } else { "B" };
    let notes = f.notes.trim().chars().take(300).collect::<String>();
    if let (Some(date), false) = (crate::planned::parse_date(&f.date), name.is_empty()) {
        let _ = sqlx::query("INSERT INTO events (date, name, kind, priority, notes, source) VALUES (?, ?, ?, ?, ?, 'manual')")
            .bind(date.to_string())
            .bind(name)
            .bind(kind)
            .bind(priority)
            .bind((!notes.is_empty()).then_some(notes))
            .execute(&state.pool)
            .await;
    }
    Redirect::to("/coach")
}

/// `POST /coach/events/{id}/delete`
pub async fn event_delete(State(state): State<AppState>, Path(id): Path<i64>) -> Redirect {
    let _ = sqlx::query("DELETE FROM events WHERE id = ?").bind(id).execute(&state.pool).await;
    Redirect::to("/coach")
}

#[derive(Deserialize, Default)]
pub struct CoachQuery {}

pub async fn page(State(state): State<AppState>, Query(_q): Query<CoachQuery>) -> Html<String> {
    let pool = &state.pool;
    let today = chrono::Utc::now().date_naive();

    // ---- FTP -----------------------------------------------------------
    let estimate = super::api::ftp_estimate(State(state.clone()), Query(super::api::FtpEstimateQuery::default()))
        .await
        .ok()
        .map(|j| j.0);
    let pending = pending_proposal(pool).await;
    let pending_html = match &pending {
        Some(p) => format!(r#"<div class="ftp-card" style="padding:.2rem 0 .2rem .8rem">{}{}</div>"#, proposal_body(p), ftp_forms(p.0, "/coach")),
        None => r#"<p class="hint">Aucune proposition en attente.</p>"#.to_string(),
    };
    let estimate_html = match &estimate {
        Some(e) => {
            let current = e["current_ftp_w"].as_i64().unwrap_or(0);
            let rows: String = e["estimates"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|x| {
                    format!(
                        "<tr><td>{} min</td><td>{} W</td><td>× {}</td><td><strong>{} W</strong></td><td>{}</td></tr>",
                        x["duration_s"].as_i64().unwrap_or(0) / 60,
                        x["best_power_w"].as_f64().unwrap_or(0.0),
                        x["factor"].as_f64().unwrap_or(1.0),
                        x["ftp_estimate_w"].as_f64().unwrap_or(0.0),
                        escape_html(x["date"].as_str().unwrap_or("")),
                    )
                })
                .collect();
            if rows.is_empty() {
                format!(r#"<p class="hint">FTP actuel : {current} W. Pas d'effort de 20 à 60 min sur les 90 derniers jours pour estimer l'FTP.</p>"#)
            } else {
                format!(
                    r#"<p class="hint">FTP actuel : {current} W. Estimations d'après vos meilleures puissances des 90 derniers jours (une absence d'effort maximal ne prouve pas une baisse : seule une hausse est suggérée).</p><div class="table-wrap"><table class="records-table"><thead><tr><th>Durée</th><th>Meilleure puissance</th><th>Coefficient</th><th>FTP estimé</th><th>Date</th></tr></thead><tbody>{rows}</tbody></table></div>"#
                )
            }
        }
        None => String::new(),
    };

    // ---- events --------------------------------------------------------
    let events: Vec<(i64, String, String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT id, date, name, kind, priority, notes FROM events WHERE date >= ? ORDER BY date, id",
    )
    .bind(today.to_string())
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let events_html = if events.is_empty() {
        r#"<p class="hint">Aucun objectif à venir. Ajoutez une course ou une échéance : l'IA planifiera la montée en charge, l'affûtage et la récupération autour.</p>"#.to_string()
    } else {
        let rows: String = events
            .iter()
            .map(|(id, date, name, kind, priority, notes)| {
                let days = crate::planned::parse_date(date).map(|d| (d - today).num_days()).unwrap_or(0);
                let when = match days {
                    0 => "aujourd'hui".to_string(),
                    1 => "demain".to_string(),
                    n => format!("J-{n}"),
                };
                format!(
                    r#"<tr><td>{date}</td><td>{when}</td><td><span class="prio">{priority}</span></td><td>{name}<br><span class="hint">{kind}{notes}</span></td><td class="seg-del-cell"><form method="post" action="/coach/events/{id}/delete" onsubmit="return confirm('Supprimer cet objectif ?');"><button type="submit" class="seg-del" title="Supprimer" aria-label="Supprimer">🗑</button></form></td></tr>"#,
                    date = escape_html(date),
                    name = escape_html(name),
                    kind = escape_html(kind),
                    priority = escape_html(priority),
                    notes = notes.as_deref().map(|n| format!(" · {}", escape_html(n))).unwrap_or_default(),
                )
            })
            .collect();
        format!(r#"<div class="table-wrap"><table class="records-table"><thead><tr><th>Date</th><th></th><th>Prio.</th><th>Objectif</th><th></th></tr></thead><tbody>{rows}</tbody></table></div>"#)
    };
    let event_form = format!(
        r#"<form method="post" action="/coach/events" class="inline-form">
<label>Date<input type="date" name="date" min="{today}" required></label>
<label>Nom<input type="text" name="name" maxlength="100" placeholder="Cyclo de printemps" required></label>
<label>Type<select name="kind"><option value="course">Course</option><option value="cyclosportive">Cyclosportive</option><option value="voyage">Voyage / séjour</option><option value="test">Test</option><option value="autre">Autre</option></select></label>
<label>Priorité<select name="priority"><option value="A">A : objectif principal</option><option value="B" selected>B</option><option value="C">C</option></select></label>
<label>Notes<input type="text" name="notes" maxlength="300"></label>
<button type="submit">Ajouter</button>
</form>"#
    );

    // ---- journal -------------------------------------------------------
    let entries: Vec<(String, String, Option<String>, String)> = sqlx::query_as(
        "SELECT kind, text, author, created_at FROM coach_journal ORDER BY id DESC LIMIT ?",
    )
    .bind(JOURNAL_SHOWN)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let journal_html = if entries.is_empty() {
        r#"<p class="hint">Rien pour l'instant : chaque message du jour publié par l'IA, et les notes qu'elle se laisse, apparaissent ici.</p>"#.to_string()
    } else {
        let items: String = entries
            .iter()
            .map(|(kind, text, author, at)| {
                let label = if kind == "memo" { "Note de l'IA" } else { "Message du jour" };
                let who = author.as_deref().map(|a| format!(" · {}", escape_html(a))).unwrap_or_default();
                let when: String = at.chars().take(16).collect();
                format!(
                    r#"<li><div class="journal-meta"><span class="badge">{label}</span><span>{when}{who}</span></div><p>{}</p></li>"#,
                    escape_html(text),
                )
            })
            .collect();
        format!(r#"<ul class="journal-list">{items}</ul>"#)
    };

    let body = format!(
        r#"{header}
<section>
<h2>Proposition de FTP</h2>{info_ftp}
{pending_html}
{estimate_html}
</section>
<section>
<h2>Objectifs</h2>{info_events}
{events_html}
{event_form}
</section>
<section>
<h2>Journal du coach</h2>{info_journal}
{journal_html}
</section>"#,
        header = layout::page_header("Coach", "Ce que l'IA a écrit, vos objectifs et les réglages qu'elle suggère.", ""),
        info_ftp = layout::info("L'IA peut suggérer un nouveau FTP quand vos meilleurs efforts le justifient. Rien ne change tant que vous n'avez pas appliqué la proposition ; l'appliquer recalcule TSS, IF et zones de tout l'historique."),
        info_events = layout::info("Les objectifs sont lus par l'IA pour organiser la progression, l'affûtage et les semaines de récupération. Priorité A : l'objectif principal de la saison."),
        info_journal = layout::info("Historique des messages du jour et notes que l'IA se laisse d'une journée à l'autre. Elle le relit avant d'écrire pour ne pas se répéter."),
    );
    Html(layout::Page::new("Coach", layout::Nav::Coach, &body).css(CSS).render())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn state() -> AppState {
        let pool = SqlitePoolOptions::new().connect("sqlite::memory:").await.unwrap();
        crate::db::migrate(&pool).await.unwrap();
        sqlx::query("INSERT INTO athlete_config (id, ftp_watts, hr_max, hr_rest) VALUES (1, 200, 190, 50)")
            .execute(&pool)
            .await
            .unwrap();
        AppState { pool }
    }

    async fn propose(pool: &SqlitePool, ftp: i64) -> i64 {
        sqlx::query("INSERT INTO ftp_proposals (ftp_watts, previous_ftp, rationale) VALUES (?, 200, 'r')")
            .bind(ftp)
            .execute(pool)
            .await
            .unwrap()
            .last_insert_rowid()
    }

    async fn ftp(pool: &SqlitePool) -> i64 {
        sqlx::query_scalar("SELECT ftp_watts FROM athlete_config WHERE id = 1").fetch_one(pool).await.unwrap()
    }

    #[tokio::test]
    async fn accepting_applies_the_ftp_once_and_rejecting_leaves_it() {
        let st = state().await;
        let id = propose(&st.pool, 220).await;
        assert!(pending_ftp_card(&st.pool).await.contains("220 W"));

        let back = || Form(BackForm { back: "/coach".into() });
        let _ = ftp_reject(State(st.clone()), Path(id), back()).await;
        assert_eq!(ftp(&st.pool).await, 200);
        // A decided proposal can't be accepted afterwards.
        let _ = ftp_accept(State(st.clone()), Path(id), back()).await;
        assert_eq!(ftp(&st.pool).await, 200);
        assert!(pending_ftp_card(&st.pool).await.is_empty());

        let id = propose(&st.pool, 225).await;
        let _ = ftp_accept(State(st.clone()), Path(id), back()).await;
        assert_eq!(ftp(&st.pool).await, 225);
        let status: String = sqlx::query_scalar("SELECT status FROM ftp_proposals WHERE id = ?").bind(id).fetch_one(&st.pool).await.unwrap();
        assert_eq!(status, "accepted");
        // Accepting twice does not re-apply anything.
        sqlx::query("UPDATE athlete_config SET ftp_watts = 210 WHERE id = 1").execute(&st.pool).await.unwrap();
        let _ = ftp_accept(State(st.clone()), Path(id), back()).await;
        assert_eq!(ftp(&st.pool).await, 210);
    }

    #[tokio::test]
    async fn events_are_created_from_the_form_and_deleted_by_the_athlete() {
        let st = state().await;
        let form = |name: &str, date: &str| Form(EventForm { date: date.into(), name: name.into(), kind: "bogus".into(), priority: "A".into(), notes: String::new() });
        let _ = event_create(State(st.clone()), form("Cyclo", "2030-05-01")).await;
        let _ = event_create(State(st.clone()), form("  ", "2030-05-01")).await; // blank name: ignored
        let _ = event_create(State(st.clone()), form("Mauvaise date", "nope")).await;
        let rows: Vec<(i64, String)> = sqlx::query_as("SELECT id, kind FROM events").fetch_all(&st.pool).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1, "course", "unknown kind falls back to the default");
        let html = page(State(st.clone()), Query(CoachQuery {})).await.0;
        assert!(html.contains("Cyclo") && html.contains("Journal du coach"));
        let _ = event_delete(State(st.clone()), Path(rows[0].0)).await;
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM events").fetch_one(&st.pool).await.unwrap();
        assert_eq!(n, 0);
    }
}
