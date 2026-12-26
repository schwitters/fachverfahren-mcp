# Tutorial

In sieben Schritten vom ersten Start bis zum eigenen Verfahren. Die Schritte 1 bis 3 kommen ohne Sprachmodell aus. Wie man das Projekt baut, steht im [README](../README.md#bauen).

1. [Den Server starten](#1-den-server-starten)
2. [Eine Frage ohne Sprachmodell stellen](#2-eine-frage-ohne-sprachmodell-stellen)
3. [Ein eigenes Verfahren schreiben](#3-ein-eigenes-verfahren-schreiben)
4. [Im Chat ausprobieren](#4-im-chat-ausprobieren)
5. [Einen Antrag freigeben](#5-einen-antrag-freigeben)
6. [Das Liegenschaftskataster anbinden](#6-das-liegenschaftskataster-anbinden)
7. [Ein Sprachmodell messen](#7-ein-sprachmodell-messen)

## 1 Den Server starten

Im Projektverzeichnis:

```sh
cargo run -p fachverfahren-server
```

Für jeden Regelsatz erscheint eine Zeile:

```text
loaded calw.hundesteuer@2026-01-01, 23 test cases passed
```

Der Server rechnet also bei jedem Start alle Testfälle nach. Eine Zeile mit `refused model/…` heißt nur, dass das Kataster noch fehlt (Schritt 6). `Strg+C` beendet den Server.

## 2 Eine Frage ohne Sprachmodell stellen

Ein Sprachmodell ruft Werkzeuge des Servers auf. Das geht auch von Hand. Legen Sie `anfrage.json` an:

```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "method": "tools/call",
  "params": {
    "name": "evaluate",
    "arguments": {
      "service": "calw.polizeiverordnung",
      "message": "Darf ich am Samstag um 19 Uhr bohren?"
    }
  }
}
```

Bei laufendem Server in einem zweiten Terminal, unter Windows mit `curl.exe` statt `curl`:

```sh
curl -s http://127.0.0.1:8750/mcp -H "Content-Type: application/json" -H "Accept: application/json, text/event-stream" --data "@anfrage.json"
```

In der Antwort steht `"status":"inputs_missing"` und unter `next_question`:

> Ich habe verstanden: Es geht um: bohren. Tag: Samstag. Uhrzeit: 19:00 Uhr. Stimmt das?

Der Server hat die Angaben selbst aus dem Satz gelesen und lässt sie bestätigen. Für die Bestätigung ersetzen Sie in `anfrage.json` die Zeile mit `message` durch diese beiden, mit der `case_id` aus Ihrer Antwort:

```text
      "case_id": "c_…",
      "answer": "Ja"
```

Derselbe Aufruf liefert jetzt `"status":"computed"`, die Antwort in `answer_text` und die Fundstellen in `explanation`. Mehr tut ein Sprachmodell hier auch nicht: Es reicht Frage und Antwort weiter.

## 3 Ein eigenes Verfahren schreiben

Als Beispiel dient die erfundene Bücherei von Musterstadt. Legen Sie das Verzeichnis `beispiel/buecherei/2026` an und darin zwei Dateien.

**Der Wortlaut**, `beispiel/buecherei/2026/satzung.md`. Jeder Absatz steht in einer Zeile:

```markdown
# Gebührensatzung der Bücherei Musterstadt

Erfundene Satzung für das Tutorial.

## § 1 Jahresgebühr

(1) Die Jahresgebühr beträgt 18 Euro. Für Personen unter 18 Jahren ist die Ausleihe kostenlos.

(2) Wer einen Familienpass der Stadt hat, zahlt die Hälfte.

## § 2 Versäumnisgebühr

Wird ein Medium verspätet zurückgegeben, fallen je Woche 1,50 Euro an.
```

**Der Regelsatz**, `beispiel/buecherei/2026/regelsatz.yaml`:

```yaml
language: admin-rules/1

ruleset:
  id: musterstadt.buecherei
  title: Gebührensatzung der Bücherei Musterstadt
  name: Bücherei Musterstadt
  examples:
    - Was kostet der Büchereiausweis?
  summary: Was der Ausweis der Bücherei im Jahr kostet
  issuer: Stadt Musterstadt
  enacted: 2025-12-01
  valid_from: 2026-01-01
  valid_to: null
  legal_basis:
    - Erfundene Satzung für das Tutorial
  source: https://example.org/satzung
  text_file: satzung.md

terms:
  familienpass:
    legal_ref: § 1 Abs. 2
    description: Ausweis der Stadt, mit dem die Jahresgebühr nur halb so hoch ist.

inputs:
  alter:
    type: number
    integer: true
    min: 0
    max: 120
    origin: register
    channel: [citizen, caseworker]
    question: Wie alt ist die Person, die den Ausweis bekommt?
    example: 35
    synonyms: [Alter, Geburtstag]
  familienpass:
    type: bool
    origin: register
    channel: [citizen, caseworker]
    question: Haben Sie einen Familienpass der Stadt?
    example: false
    synonyms: [Pass, Ermäßigung]

parameters:
  jahresgebuehr: { type: amount, value: 18, legal_ref: § 1 Abs. 1 }
  altersgrenze:  { type: number, value: 18, legal_ref: § 1 Abs. 1 }

rules:
  kostenlos:
    legal_ref: § 1 Abs. 1
    type: bool
    value: alter < altersgrenze

  gebuehr:
    legal_ref: § 1 Abs. 1, 2
    type: amount
    value: if(kostenlos, 0 EUR, if(familienpass, jahresgebuehr / 2, jahresgebuehr))

outputs:
  result:
    - gebuehr
  answer_template:
    - applies_when: kostenlos
      text: Der Ausweis ist für Personen unter 18 Jahren kostenlos.
    - applies_when: not kostenlos
      text: Der Ausweis kostet {gebuehr} Euro im Jahr.
    - text: Das ist eine unverbindliche Auskunft.

explanation:
  - legal_ref: § 1 Abs. 1
    text: Die Jahresgebühr beträgt {jahresgebuehr} Euro. Unter 18 Jahren ist die Ausleihe kostenlos.
  - legal_ref: § 1 Abs. 2
    applies_when: not kostenlos and familienpass
    text: Mit Familienpass halbiert sich die Gebühr.

human_decision:
  fields: []
  steps: []

open_questions: []

tests:
  - id: B1
    title: Erwachsene Person
    inputs: { alter: 35, familienpass: false }
    expected: { status: computed, gebuehr: 18 }
  - id: B2
    title: Mit Familienpass
    inputs: { alter: 35, familienpass: true }
    expected: { status: computed, gebuehr: 9 }
  - id: B3
    title: Kind, der Familienpass ist egal
    inputs: { alter: 17 }
    expected: { status: computed, gebuehr: 0 }
  - id: B4
    title: Am 18. Geburtstag wird es kostenpflichtig
    inputs: { alter: 18, familienpass: false }
    expected: { status: computed, gebuehr: 18 }
  - id: B5
    title: Der Familienpass fehlt
    inputs: { alter: 35 }
    expected: { status: inputs_missing, field: familienpass }
```

| Abschnitt | Wofür |
| --- | --- |
| `inputs` | was die Person sagen muss, mit der Frage des Servers. `synonyms` helfen dem Modell, das Feld zu finden |
| `parameters` | die Zahlen der Satzung, jede mit Fundstelle |
| `rules` | die Regeln. Gefragt wird nur, was für das Ergebnis nötig ist: Bei Kindern also nicht nach dem Familienpass |
| `outputs` | das Ergebnis und die Antwort. Teile mit `applies_when` erscheinen nur, wenn die Bedingung zutrifft |
| `explanation` | die Begründung. Jede Fundstelle muss es in `satzung.md` geben |
| `tests` | mindestens fünf Fälle mit erwartetem Ergebnis |

Starten Sie den Server mit diesem Verzeichnis:

```sh
# Linux und macOS
FACHVERFAHREN_RULESETS=beispiel cargo run -p fachverfahren-server
```

```powershell
# Windows (PowerShell)
$env:FACHVERFAHREN_RULESETS = "beispiel"
cargo run -p fachverfahren-server
```

```text
loaded musterstadt.buecherei@2026-01-01, 5 test cases passed
```

**Machen Sie einen Fehler.** Schreiben Sie im Testfall `B2` statt `9` den Wert `10` und starten Sie neu:

```text
refused beispiel/buecherei/2026/regelsatz.yaml: failed test cases:
  tests.B2: gebuehr: expected 10 EUR, found 9 EUR
```

Der Server lädt den Regelsatz nicht. Ebenso weist er Tippfehler, falsche Einheiten und Fundstellen zurück, die es im Wortlaut nicht gibt. Stellen Sie danach die `9` wieder her.

Eine echte Satzung ist meist länger und nicht überall eindeutig. Solche Stellen gehören unter `open_questions`, mit der getroffenen Annahme. Gute Vorlagen sind `verfahren/bewohnerparken` (kurz) und `verfahren/hundesteuer` (ausführlich). Alle Schlüssel beschreibt die [Spezifikation](spec.md) in den Abschnitten 3 und 4.

## 4 Im Chat ausprobieren

Dafür brauchen Sie ein [Sprachmodell](../README.md#sprachmodell). Der Server aus Schritt 3 läuft weiter, in einem zweiten Terminal startet die Chatseite:

```sh
# Linux und macOS
CHAT_MODEL_URL=http://127.0.0.1:8080/v1 cargo run -p fachverfahren-chat
```

```powershell
# Windows (PowerShell)
$env:CHAT_MODEL_URL = "http://127.0.0.1:8080/v1"
cargo run -p fachverfahren-chat
```

Öffnen Sie <http://127.0.0.1:8760/> und fragen Sie: „Was kostet der Büchereiausweis?“ Der Server fragt nach Alter und Familienpass, danach steht das Ergebnis da. Unter „So kommt das Ergebnis zustande“ sehen Sie die Begründung, rechts jeden Werkzeugaufruf des Modells.

Beenden Sie den Server und starten Sie ihn ohne `FACHVERFAHREN_RULESETS`, dann stehen wieder die Verfahren der Stadt Calw bereit. In PowerShell vorher `Remove-Item Env:FACHVERFAHREN_RULESETS` ausführen. Fragen zum Ausprobieren:

- „Ich habe seit März einen Dackel. Was zahle ich 2026?“
- „Was kostet eine weggeworfene Zigarettenkippe?“
- „Was kostet ein Bewohnerparkausweis?“

Das Fachverfahren erkennt der Chat selbst. Die Hilfe unter `/hilfe` erklärt den Ablauf mit Diagrammen.

## 5 Einen Antrag freigeben

1. Im Chat bei „Ich bin“ **Bürger** wählen und eine Berechnung abschließen.
2. „Ich möchte den Antrag stellen“ schreiben. Es entsteht ein Entwurf mit einem Link.
3. Dem Link folgen, den Code `freigabe-demo` eingeben, die Angaben prüfen und freigeben.

Einen Weg am Menschen vorbei gibt es nicht: Kein Werkzeug des Modells kann einen Entwurf freigeben. Öffnen Sie die Seite von einem anderen Rechner aus, setzen Sie vorher `FACHVERFAHREN_APPROVAL_URL` auf die Adresse des Servers.

## 6 Das Liegenschaftskataster anbinden

Für die Grundsteuer kann der Server Werte im Kataster nachschlagen, statt danach zu fragen. Die offenen Daten des Landes holt ein eigenes Programm. Es braucht `curl` und Internet:

```sh
cargo run -p fachverfahren-import -- imports/kataster-calw.yaml data/kataster-calw.gpkg
```

Beim nächsten Start meldet der Server `loaded Liegenschaftskataster` und die Zahl der Objekte. Im Betrieb ist kein Internet mehr nötig.

## 7 Ein Sprachmodell messen

`dialogs/dialogs.json` enthält Gespräche mit erwartetem Ergebnis. Ein Skript spielt die Person und prüft, ob das Modell Angaben unverfälscht weitergibt. Es braucht Python 3, den laufenden Server mit den Verfahren der Stadt Calw und ein Sprachmodell:

```sh
python3 dialogs/run.py --model-url http://127.0.0.1:8080/v1 --model NAME --runs 1 --only ein-hund polizei-bohren
```

Ohne `--only` laufen alle Gespräche. Je nach Modell und Rechner dauert das von einigen Minuten bis zu Stunden. Unter Windows heißt das Programm meist `python` statt `python3`.

## Wie es weitergeht

- [Spezifikation](spec.md): alle Schlüssel der Regelsätze, Werkzeuge, Rollen und offene Fragen
- [Regeln für den Code](coding_rust.md): vor der ersten Änderung am Rust-Code lesen
