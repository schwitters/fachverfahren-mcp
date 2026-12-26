//! The HTML of the approval page. It works without scripts.

use crate::caller::Caller;
use crate::draft_store::{Draft, DraftState, Entry, Origin};
use crate::german;

/// Makes text safe inside elements and quoted attributes.
fn escape(text: &str) -> String {
    let mut safe = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => safe.push_str("&amp;"),
            '<' => safe.push_str("&lt;"),
            '>' => safe.push_str("&gt;"),
            '"' => safe.push_str("&quot;"),
            '\'' => safe.push_str("&#39;"),
            _ => safe.push(c),
        }
    }
    safe
}

/// The frame of every page; `main` is HTML.
fn page(title: &str, caller: Option<Caller>, main: &str) -> String {
    let controls = caller.map_or(String::new(), |caller| {
        format!(
            "<nav><a href=\"/\">Offene Entwürfe</a>\
             <form method=\"post\" action=\"/logout\"><button>Abmelden</button></form></nav>\
             <p class=\"who\">Angemeldet: {}</p>",
            escape(caller.title())
        )
    });
    format!(
        "<!DOCTYPE html>\n<html lang=\"de\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{title}</title>\n<link rel=\"stylesheet\" href=\"/style.css\">\n</head>\n<body>\n\
         <header><strong>Freigabe</strong>{controls}</header>\n\
         <main>\n<h1>{title}</h1>\n{main}\n</main>\n</body>\n</html>\n",
        title = escape(title),
    )
}

pub(super) fn notice(text: &str, caller: Option<Caller>) -> String {
    let main = format!("<p class=\"notice\">{}</p>", escape(text));
    page("Hinweis", caller, &main)
}

pub(super) fn sign_in(draft: Option<&str>, was_wrong: bool) -> String {
    let error = if was_wrong {
        "<p class=\"notice bad\" role=\"alert\">Der Code ist falsch.</p>"
    } else {
        ""
    };
    let draft = draft.map_or(String::new(), |id| {
        format!(
            "<input type=\"hidden\" name=\"draft\" value=\"{}\">",
            escape(id)
        )
    });
    let main = format!(
        "{error}<p>Hier prüfen Sie Anträge, die ein Assistent für Sie vorbereitet hat. \
         Erst Ihre Freigabe macht daraus einen Antrag.</p>\n\
         <form class=\"sign-in\" method=\"post\" action=\"/login\">{draft}\
         <label for=\"code\">Code für die Freigabe</label>\
         <input id=\"code\" name=\"code\" type=\"password\" autocomplete=\"off\" required autofocus>\
         <button class=\"main\">Anmelden</button></form>\n\
         <p class=\"muted\">Geben Sie diesen Code nie im Chat ein.</p>"
    );
    page("Anmelden", None, &main)
}

pub(super) fn list(drafts: &[Draft], caller: Caller) -> String {
    let items: String = drafts
        .iter()
        .map(|draft| {
            format!(
                "<li><a href=\"/drafts/{}\">Entwurf vom {}</a><br>{}</li>\n",
                escape(&draft.id),
                german::date(draft.created_at.date_naive()),
                escape(&draft.content.answer_text),
            )
        })
        .collect();
    let main = if items.is_empty() {
        "<p>Es wartet kein Entwurf auf Ihre Freigabe.</p>".to_owned()
    } else {
        format!("<ul class=\"drafts\">\n{items}</ul>")
    };
    page("Offene Entwürfe", Some(caller), &main)
}

pub(super) fn draft(draft: &Draft, is_current: bool, caller: Caller) -> String {
    let rows: String = draft.content.entries.iter().map(row).collect();
    let assumptions: String = draft
        .content
        .assumptions
        .iter()
        .map(|text| format!("<li>{}</li>", escape(text)))
        .collect();
    let assumptions = if assumptions.is_empty() {
        assumptions
    } else {
        format!("<h2>Annahmen der Berechnung</h2>\n<ul>{assumptions}</ul>\n")
    };
    let main = format!(
        "{state}\n<h2>Ergebnis</h2>\n<p class=\"result\">{result}</p>\n\
         <h2>Angaben</h2>\n<table>\n<thead><tr><th scope=\"col\">Frage</th>\
         <th scope=\"col\">Angabe</th><th scope=\"col\">Eingetragen von</th></tr></thead>\n\
         <tbody>\n{rows}</tbody>\n</table>\n{assumptions}\
         <p class=\"muted\">Fassung {version}, Entwurf {id} vom {created}</p>\n{actions}",
        state = state(draft, is_current),
        result = escape(&draft.content.answer_text),
        version = escape(&draft.version),
        id = escape(&draft.id),
        created = german::date(draft.created_at.date_naive()),
        actions = actions(draft, is_current),
    );
    page("Antrag prüfen", Some(caller), &main)
}

fn row(entry: &Entry) -> String {
    let (class, origin) = match entry.origin {
        Origin::Assistant => ("assistant", "Assistent"),
        Origin::Caseworker => ("staff", "Sachbearbeitung"),
        Origin::Register => ("register", "Register"),
    };
    format!(
        "<tr><td>{}</td><td class=\"answer\">{}</td>\
         <td><span class=\"origin {class}\">{origin}</span></td></tr>\n",
        escape(&entry.question),
        escape(&entry.answer),
    )
}

fn state(draft: &Draft, is_current: bool) -> String {
    let (class, text) = match draft.state {
        DraftState::Created if is_current => (
            "",
            format!(
                "Dieser Entwurf ist noch nicht abgesendet. Prüfen Sie alle Angaben. \
                 Sie können ihn bis {} freigeben.",
                german::date(draft.valid_until.date_naive())
            ),
        ),
        DraftState::Created => (
            "bad",
            "Die Regeln haben sich seit diesem Entwurf geändert. Er lässt sich nicht mehr \
             freigeben. Bitte lassen Sie im Chat einen neuen Entwurf anlegen."
                .to_owned(),
        ),
        DraftState::Approved => (
            "good",
            format!(
                "Der Antrag ist gestellt. Er hat die Nummer {}.",
                draft.application_id.as_deref().unwrap_or("unbekannt")
            ),
        ),
        DraftState::Discarded => (
            "",
            "Dieser Entwurf wurde verworfen oder durch einen neueren ersetzt. \
             Aus ihm ist kein Antrag entstanden."
                .to_owned(),
        ),
        DraftState::Expired => (
            "",
            "Dieser Entwurf ist abgelaufen. Aus ihm ist kein Antrag entstanden.".to_owned(),
        ),
    };
    format!(
        "<p class=\"notice {class}\" role=\"status\">{}</p>",
        escape(&text)
    )
}

fn actions(draft: &Draft, is_current: bool) -> String {
    if draft.state != DraftState::Created {
        return String::new();
    }
    let button = |action: &str, class: &str, label: &str| {
        format!(
            "<form method=\"post\" action=\"/drafts/{}/{action}\">\
             <button class=\"{class}\">{label}</button></form>",
            escape(&draft.id)
        )
    };
    let approve = if is_current {
        button("approve", "main", "Freigeben")
    } else {
        String::new()
    };
    let discard = button("discard", "", "Verwerfen");
    format!("<div class=\"actions\">{approve}{discard}</div>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_cannot_become_markup() {
        assert_eq!(
            escape("<b a='1' c=\"2\">&"),
            "&lt;b a=&#39;1&#39; c=&quot;2&quot;&gt;&amp;"
        );
        assert!(!notice("<script>", None).contains("<script>"));
    }
}
