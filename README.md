<div align="center">

# Chat with your Verordnung

**Fragen zu Satzungen beantworten, mit einem kleinen Sprachmodell, das nicht rechnen muss**

[![CI](https://github.com/schwitters/fachverfahren-mcp/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/schwitters/fachverfahren-mcp/actions/workflows/ci.yml)
[![Lizenz: MIT](https://img.shields.io/badge/Lizenz-MIT-0b5f58)](#lizenz)
![Rust 1.100](https://img.shields.io/badge/Rust-1.100-b7410e)
![Linux, macOS, Windows](https://img.shields.io/badge/Linux%20%C2%B7%20macOS%20%C2%B7%20Windows-555)

[Schnellstart](#schnellstart) · [Bauen](#bauen) · [Tutorial](doc/tutorial.md) · [Verfahren](#enthaltene-verfahren) · [Spezifikation](doc/spec.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="doc/bilder/chat-dark.png">
  <img src="doc/bilder/chat-light.png" width="860" alt="Chat zur Frage „Darf ich am Samstag um 19 Uhr bohren?“: links Antwort und Begründung mit Fundstellen, rechts die Werkzeugaufrufe des Modells">
</picture>

</div>

`fachverfahren-mcp` ist ein Prototyp. Die Regeln einer Satzung stehen in einer lesbaren Datei, ein Server rechnet damit, und das Sprachmodell vermittelt nur zwischen Mensch und Server.

- **Das Modell rechnet nicht.** Es reicht Fragen und Antworten weiter. Ergebnis, Rechenweg und Fundstellen kommen vom Server.
- **Jede Satzung ist ein Regelsatz.** Die YAML-Datei enthält Angaben, Regeln, Antworttexte und Testfälle. Ein Regelsatz mit fehlgeschlagenem Testfall wird nicht geladen.
- **Anträge gibt ein Mensch frei.** Das Modell kann nur Entwürfe anlegen.

```mermaid
flowchart LR
  person(["Person"]) <-->|Alltagssprache| modell["Sprachmodell<br>vermittelt"]
  modell <-->|MCP| server["Server<br>fragt, rechnet, begründet"]
  regeln[("Regelsätze<br>mit Testfällen")] --> server
  kataster[("Kataster")] --> server
  server -->|Entwurf| freigabe["Freigabeseite"]
  person -->|gibt frei| freigabe
```

> [!WARNING]
> **Nur zum Ausprobieren.** Die Zugangscodes sind fest eingebaut und keine Geheimnisse. Chatseite und Freigabeseite sind in der Voreinstellung im ganzen lokalen Netz erreichbar. Nicht ins Internet stellen.

## Enthaltene Verfahren

14 Verfahren der Stadt Calw. Alle sind **nicht amtliche Lesarten** und keine Rechtsberatung.

| Bereich | Verfahren |
| --- | --- |
| Steuern | [Hundesteuer](verfahren/hundesteuer), [Grundsteuer](verfahren/grundsteuer), [Gewerbesteuer](verfahren/gewerbesteuer), [Vergnügungssteuer](verfahren/vergnuegungssteuer) |
| Kinder und Bildung | [Kita](verfahren/kita), [Schulkindbetreuung](verfahren/schulkindbetreuung), [Musikschule](verfahren/musikschule) |
| Wohnen und Ordnung | [Abwasser](verfahren/abwasser), [Bewohnerparken](verfahren/bewohnerparken), [Polizeiverordnung](verfahren/polizeiverordnung) |
| Rathaus und Veranstaltungen | [Verwaltungsgebühren](verfahren/verwaltungsgebuehren), [Friedhof](verfahren/friedhof), [Hallenmiete](verfahren/hallen), [Märkte](verfahren/markt) |

## Schnellstart

Voraussetzungen sind Git, Rust und ein C-Compiler, siehe [Bauen](#bauen).

```sh
git clone git@github.com:schwitters/fachverfahren-mcp.git
cd fachverfahren-mcp
cargo run -p fachverfahren-server
```

Der Server prüft beim Start alle Regelsätze und meldet dann `listening on http://127.0.0.1:8750/mcp`. Starten Sie ihn immer aus dem Projektverzeichnis, sonst findet er `verfahren/` nicht.

Für die Chatseite brauchen Sie zusätzlich ein [Sprachmodell](#sprachmodell). In einem zweiten Terminal:

```sh
# Linux und macOS
CHAT_MODEL_URL=http://127.0.0.1:8080/v1 cargo run -p fachverfahren-chat
```

```powershell
# Windows (PowerShell)
$env:CHAT_MODEL_URL = "http://127.0.0.1:8080/v1"
cargo run -p fachverfahren-chat
```

Dann <http://127.0.0.1:8760/> öffnen. Wie es weitergeht, zeigt das [Tutorial](doc/tutorial.md). Es beginnt ohne Sprachmodell.

Die **Hilfe** erklärt mit Diagrammen, wie aus einer Satzung ein Regelsatz wird, wie eine Auskunft abläuft und was die Werkzeuge tun. Sie steht bei laufender Chatseite unter <http://127.0.0.1:8760/hilfe>, im Repository als [help.html](crates/chat/src/help.html). GitHub zeigt davon nur den Quelltext.

## Bauen

Die Rust-Version steht in `rust-toolchain.toml`. `rustup` lädt sie beim ersten Aufruf von `cargo` selbst nach. Der C-Compiler wird für das mitgelieferte SQLite gebraucht, eine eigene Datenbank nicht. Der erste Bau braucht Internet.

### Linux

```sh
# Debian, Ubuntu
sudo apt install build-essential curl git
# Fedora
sudo dnf install gcc curl git

curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
. "$HOME/.cargo/env"

cargo build --release
```

### macOS

```sh
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
. "$HOME/.cargo/env"

cargo build --release
```

Das gilt für Apple Silicon und Intel. Fragt macOS, ob das Programm eingehende Verbindungen annehmen darf, geht es um die Chat- und die Freigabeseite.

### Windows

In PowerShell, mit den C++-Build-Tools von Microsoft:

```powershell
winget install Git.Git
winget install Rustlang.Rustup
winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

Danach ein neues Terminal öffnen:

```powershell
cargo build --release
```

Anders als unter Linux und macOS beschränkt der Server die Rechte von Datenbank und Protokoll hier nicht selbst. Die Dateien erben die Rechte ihres Verzeichnisses. Alternativ läuft alles unter WSL 2 nach der Anleitung für Linux.

### Ergebnis

| Programm in `target/release/` | Aufgabe |
| --- | --- |
| `fachverfahren-server` | MCP-Server und Freigabeseite |
| `fachverfahren-chat` | Chatseite zum Ausprobieren, mit Hilfe unter `/hilfe` |
| `fachverfahren-import` | holt Geodaten in eine lokale Datei |

Unter Windows enden die Namen auf `.exe`. Der Server braucht zur Laufzeit die Verzeichnisse `verfahren/` und `model/`.

### Was geprüft ist

| System | Stand |
| --- | --- |
| Linux (x86-64) | gebaut, alle Tests bestanden, im Einsatz |
| Windows (x86-64) | gebaut, alle Tests bestanden, Server gestartet und befragt, jeweils auf GitHub Actions; Chatseite dort nicht ausprobiert |
| macOS (Apple Silicon) | im Dezember 2026 einmal wie Windows geprüft, seither nicht mehr automatisch |

## Sprachmodell

Die Chatseite spricht jede Schnittstelle an, die `/v1/chat/completions` im Format von OpenAI mit Werkzeugaufrufen anbietet. Sie muss über `http://` erreichbar sein, `https://` und Zugangsschlüssel unterstützt die Seite nicht.

Erprobt ist sie mit `llama-server` aus [llama.cpp](https://github.com/ggml-org/llama.cpp) und den Modellen Gemma 4 12B und Muse Glimmer 1.5 30B:

```sh
llama-server --model /pfad/zum/modell.gguf --port 8080 --jinja
```

Das Modell muss Werkzeuge aufrufen können.

Beide Modelle eignen sich, Muse Glimmer 1.5 30B arbeitet aber zuverlässiger: In 42 Testgesprächen mit je fünf Läufen blieb es in 210 von 210 Läufen fehlerfrei, das kleinere Gemma 4 12B in 200 von 210. Gemessen wurde am 26.12.2026 mit damals 8 Verfahren, Einzelheiten stehen in der [Spezifikation](doc/spec.md), Abschnitt 10.

## Einstellungen

Alles wird über Umgebungsvariablen eingestellt, nur `CHAT_MODEL_URL` ist Pflicht.

| Variable | Vorgabe | Bedeutung |
| --- | --- | --- |
| `FACHVERFAHREN_LISTEN` | `127.0.0.1:8750` | Adresse des MCP-Zugangs |
| `FACHVERFAHREN_RULESETS` | `verfahren` | Verzeichnis mit den Regelsätzen |
| `FACHVERFAHREN_MODEL` | `model` | Datenmodell und Anbindung der Register |
| `FACHVERFAHREN_DATABASE` | `fachverfahren.db` | Datenbank für Fälle und Entwürfe |
| `FACHVERFAHREN_LOG` | `protokoll.jsonl` | Protokoll der Aufrufe, ohne Angaben der Personen |
| `FACHVERFAHREN_APPROVAL_LISTEN` | `0.0.0.0:8770` | Adresse der Freigabeseite |
| `FACHVERFAHREN_APPROVAL_URL` | `http://127.0.0.1:8770` | Adresse der Freigabeseite, wie sie im Chat als Link erscheint |
| `CHAT_MODEL_URL` | – | Adresse des Sprachmodells |
| `CHAT_MODEL` | `gemma-4-12b-qat` | Name des Modells |
| `CHAT_MCP_URL` | `http://127.0.0.1:8750/mcp` | Adresse des MCP-Servers |
| `CHAT_LISTEN` | `0.0.0.0:8760` | Adresse der Chatseite |

Mit `CHAT_LISTEN=127.0.0.1:8760` und `FACHVERFAHREN_APPROVAL_LISTEN=127.0.0.1:8770` bleibt alles auf dem eigenen Rechner.

## Aufbau

| Verzeichnis | Inhalt |
| --- | --- |
| `verfahren/<name>/<jahr>/` | je Fassung: `regelsatz.yaml`, Wortlaut `satzung.md`, Original als PDF |
| `crates/expr` | rechnet Ausdrücke mit Einheiten, Daten und Uhrzeiten |
| `crates/rules` | lädt, prüft und wertet Regelsätze aus |
| `crates/server` | MCP-Server, Fälle, Freigabeseite |
| `crates/chat` | Chatseite und Hilfe |
| `crates/import` | Import von Geodaten |
| `model/`, `imports/` | Datenmodell und Beschreibung der Quellen |
| `dialogs/` | Gespräche, mit denen Sprachmodelle gemessen werden |
| `doc/` | [Tutorial](doc/tutorial.md), [Spezifikation](doc/spec.md), [Regeln für den Code](doc/coding_rust.md) |

## Tests

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Dasselbe prüft [GitHub Actions](.github/workflows/ci.yml) bei jedem Push auf `main` und bei jedem Pull Request, auf Linux und Windows. Dazu baut es die Programme, startet den Server und stellt ihm die Frage aus dem Tutorial. Die fertigen Programme hängen 14 Tage lang am jeweiligen Lauf.

Die Tests brauchen weder Netz noch Sprachmodell. Die Gespräche unter `dialogs/` laufen getrennt davon gegen ein echtes Modell, siehe [Tutorial, Schritt 7](doc/tutorial.md#7-ein-sprachmodell-messen).

## Häufige Probleme

| Meldung | Ursache |
| --- | --- |
| `no usable ruleset` | Der Server läuft nicht im Projektverzeichnis, oder kein Regelsatz ist gültig. Die Gründe stehen in den Zeilen mit `refused`. |
| `set CHAT_MODEL_URL` | Die Adresse des Sprachmodells fehlt. |
| `Address already in use` | Die Adresse ist belegt, meist von einem noch laufenden Server. |
| `linker 'cc' not found`, `link.exe not found` | Der C-Compiler fehlt, siehe [Bauen](#bauen). |
| `refused model/…` | Die Katasterdatei fehlt. Das ist in Ordnung, der Server fragt dann nach den Werten. |

## Lizenz

Das Projekt steht unter der [MIT-Lizenz](LICENSE). Davon ausgenommen sind:

- **Satzungen und Verordnungen der Stadt Calw:** die PDF-Dateien und die Abschriften `satzung.md` unter `verfahren/`, siehe [verfahren/LIZENZ.md](verfahren/LIZENZ.md). Die Regelsätze `regelsatz.yaml` stehen dagegen unter der MIT-Lizenz.
- **Mermaid:** Die Datei unter `crates/chat/src/vendor/` hat eine [eigene MIT-Lizenz](crates/chat/src/vendor/mermaid.LICENSE).
