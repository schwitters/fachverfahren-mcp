# Spezifikation: Fachverfahren-MCP (Prototyp)

25\. Dez. 2026 · @mk

## 1 Ziel und Abgrenzung

Der Prototyp ist ein MCP-Server, der ein Fachverfahren vollständig aus einem Regelsatz ableitet und sich mit einem kleinen Sprachmodell (Gemma 4 12B) bedienen lässt. Erstes Fachverfahren ist die Hundesteuer der Stadt Calw. Inzwischen gibt es vierzehn, siehe „Vorhandene Regelsätze“ in Abschnitt 3.

Der Prototyp zeigt vier Dinge:

- Ein Regelsatz in einer kleinen DSL erzeugt Schema, Auskunft, Berechnung, Prüfung und Tests.
- Neun generische Werkzeuge genügen. Ein weiteres Fachverfahren braucht einen neuen Regelsatz, aber kein neues Werkzeug.
- Das Sprachmodell vermittelt nur zwischen Person und Server. Es rechnet nicht, deutet nicht und entscheidet nicht. Es wählt ein Werkzeug, gibt Angaben im Wortlaut weiter und gibt die Antwort des Servers wieder. Alles, was der Server übernehmen kann, übernimmt der Server.
- Der Assistent legt nur Entwürfe ab. Absenden kann allein der Bürger auf einer Freigabeseite.

Nicht Teil des Prototyps:

- echte Anmeldung mit Online-Ausweis oder Wallet (wird simuliert),
- Anbindung an ein echtes Fachverfahren, eine E-Akte oder eine Kasse,
- echte personenbezogene Daten (nur Testdaten),
- rechtsverbindliche Auskünfte. Jede Antwort trägt `binding: false`.

Erfolgsmaß: Von 20 festgelegten Dialogen zur Hundesteuer führt das kleine Modell mindestens 18 fehlerfrei (richtiges Werkzeug, richtige Felder, Betrag unverändert wiedergegeben). Wie oft ein Dialog wiederholt wird, steht in Abschnitt 10. Die Schwelle ist ein Vorschlag.

## 2 Architektur

Der Server besteht aus zehn Komponenten. Jede hat genau eine Aufgabe und lässt sich einzeln testen.

| Komponente | Aufgabe | Vorschlag für den Prototyp |
| --- | --- | --- |
| Regelsätze | Fachregeln je Satzung und Fassung | YAML-Dateien im Repository |
| Lader und Prüfer | liest Regelsätze, prüft sie gegen das Schema, führt ihre Testfälle aus | beim Start; ein Regelsatz mit rotem Test wird nicht geladen |
| Ausdrucksmaschine | rechnet Zahlen und Daten | eigener Parser, Dezimalzahlen, kein `eval` |
| Regelauswerter | wertet einen Regelsatz mit Angaben aus | bedarfsgesteuert: fragt nur nach Angaben, die das Ergebnis braucht |
| Registersuche | findet Angaben in lokalen Kopien von Registern | semantisches Modell und Anbindungen als YAML, siehe Abschnitt 14 |
| Fallspeicher | hält Fälle, Entwürfe und freigegebene Anträge | SQLite |
| Rechteprüfung | Code zu Rolle und Kanal, Rechte je Objektart und Feld | vor jedem Werkzeugaufruf |
| MCP-Schicht | die neun Werkzeuge | offizielles Rust-SDK für MCP, Transport Streamable HTTP |
| Freigabeseite | zeigt einen Entwurf und nimmt die Freigabe entgegen | kleine Webseite am selben Server |
| Protokoll | schreibt jeden Aufruf mit | JSONL, nur anhängend |

Ablauf einer Auskunft mit anschließendem Antrag:

1. Das Modell ruft `evaluate` mit den bisher bekannten Angaben auf.
2. Die Rechteprüfung bestimmt Rolle und Kanal und verwirft Felder, die der Kanal nicht setzen darf.
3. Der Regelauswerter legt einen Fall an oder ergänzt ihn und wertet aus.
4. Der Server antwortet mit einem von vier Status (Abschnitt 6). Bei fehlenden Angaben nennt er genau eine nächste Frage.
5. Ist berechnet, ruft das Modell auf Wunsch des Bürgers `propose_submission` auf.
6. Der Server prüft erneut, legt einen Entwurf ab und gibt die Freigabe-Adresse zurück.
7. Der Bürger öffnet die Adresse, meldet sich an, prüft und gibt frei. Erst jetzt entsteht ein Antrag.

Grundsatz für alle Komponenten: Fachlogik steht nur im Regelsatz. Der Code kennt keine Hundesteuer.

## 3 Regelsatz-Format

Ein Regelsatz ist eine YAML-Datei mit festen Schlüsselwörtern. Der Kern ist für alle Fachverfahren gleich; nur die Inhalte unterscheiden sich.

| Schlüsselwort | Inhalt | Pflicht |
| --- | --- | --- |
| `language` | Version des Kerns, z. B. `admin-rules/1` | ja |
| `uses` | Liste der genutzten Bausteine, z. B. `[levy/1, deadlines/1]` | nein |
| `ruleset` | `id`, `title`, optional `name`, `examples`, `shared_words`, `own_words`, `not_covered` und `summary`, `issuer`, `enacted`, `valid_from`, `valid_to`, `version_date`, `replaces`, `legal_basis`, `source`, `text_file` | ja |
| `terms` | je Begriff: `description` (mit Abgrenzung), `legal_ref`, `synonyms` | ja |
| `types` | benannte Typen, die Eingaben, Parameter, Tabellen und Regeln wiederverwenden | nein |
| `inputs` | je Feld: `type`, `origin`, `channel`, `question`, `example`, `synonyms`, `optional`, `default`, `empty_means`, `relevant_when`, bei Listen `item_label` | ja |
| `parameters` | benannte Konstanten mit `type` und `value`, z. B. Steuersätze | nein |
| `tables` | Tabellen mit einer bis drei Achsen, z. B. Gebührenverzeichnisse und Staffeln | nein |
| `rules` | je Regel: `legal_ref`, `type`, `kind`, und entweder `when` (Bedingung) oder `value` (Ausdruck) | ja |
| `outputs` | welche Regeln als Ergebnis und Nebenwert ausgegeben werden, mit `answer_template` | ja |
| `explanation` | Herleitung in Sätzen, je Schritt: `text`, `legal_ref`, `for_each`, `applies_when` | nein |
| `deadlines` | je Frist: `legal_ref`, `for_each`, `applies_when`, `from` und `duration` oder `annual`, `form`, `note` | nein |
| `human_decision` | Felder und Schritte, die ein Mensch entscheidet | ja |
| `open_questions` | je Frage: `id`, `legal_ref`, `question`, `affects`, `applies_when`, `assumption` | nein |
| `tests` | je Fall: `id`, `title`, `channel` (Vorgabe `caseworker`), `inputs`, `as_of` (optional), `expected` | ja, mindestens 5 |

Schlüsselwörter, Funktionen, Status und Fehlercodes sind englisch. Fachliche Namen (Felder, Begriffe, Regeln, Parameter) und alle Texte bleiben deutsch, weil sie Rechtsbegriffe der Satzung abbilden.

Gesetzestext:

- `text_file` (optional) nennt eine Markdown-Datei im selben Verzeichnis mit dem Wortlaut der Satzung. Pfade sind nicht erlaubt.
- Jede Zeile ist ein Baustein: `## § 5 Überschrift`, ein Absatz `(2) …`, eine Nummer `1. …` oder, eingerückt, die Fortsetzung einer Nummer. Was vor dem ersten Paragrafen steht, liest der Server nicht. Nachträglich eingefügte Absätze und Nummern dürfen einen Buchstaben tragen: `(1a)`, `30a.`.
- Ordnungen ohne Paragrafen haben Abschnitte mit Nummern, `## Nr. 5.1 Überschrift`, oder mit Namen, `## „Einzelunterricht“ Überschrift`. Die Fundstelle heißt dann ebenso: `Nr. 5.1 Abs. 2`, `„Einzelunterricht“ Nr. 1`.
- Beim Laden muss jede `legal_ref` des Regelsatzes zu einer Stelle im Text führen. Sonst wird er abgewiesen. Ob eine genannte Satznummer stimmt, prüft der Server nicht; er liefert dann den ganzen Absatz.
- Der Text dient der Auskunft. Gerechnet wird nur mit den Regeln.

`name` ist der kurze Name für Auswahllisten, `examples` sind typische Fragen der Bürger. Beide zeigt die Chatseite.

`shared_words` sind Wörter, die auch ein anderes Verfahren meinen können, etwa „Betreuung“ bei Kita und Schulkindbetreuung. `own_words` klären in einem solchen Fall, dass dieses Verfahren gemeint ist, etwa „Kindergarten“. Beide müssen Einzelwörter mit mindestens vier Buchstaben sein; gefunden werden sie auch in Zusammensetzungen („Kitaplatz“). Steht dasselbe mehrdeutige Wort bei mindestens zwei Verfahren, gehört das vom Modell gewählte dazu und nennt die Nachricht nicht genau dieses mit einem eigenen Wort, fragt der Server beim ersten Aufruf von `evaluate`:

- Die Frage ist `next_question` mit `field: service` und den Namen der Verfahren als `options`. Der Fall ist angelegt, enthält aber noch keine Angaben und erscheint in keiner Liste.
- Die Antwort kommt wie jede andere als `answer` mit der `case_id`. Der Server ordnet sie zu, wertet die erste Nachricht aus und rechnet mit dem gewählten Verfahren weiter, auch wenn das Modell weiter das alte `service` schickt.
- Er fragt nicht, wenn die Person das Verfahren selbst gewählt hat. Das teilt die Chatseite in `_meta` mit: `"fachverfahren/chosen-service": "<id>"`.

`not_covered` sind Wörter für Anliegen, nach denen hier gefragt wird, die aber kein Verfahren abdeckt, etwa „Reisepass“. Kommt eines in der ersten Nachricht vor und ergibt sie sonst keine Angabe, endet `evaluate` mit dem Status `not_covered`, ohne einen Fall anzulegen. „Eine Kopie meines Reisepasses“ bleibt dagegen eine Kopie. Dasselbe gilt, wenn eine nicht verstandene Antwort ein solches Wort enthält. Für die Sachbearbeitung gilt es nicht. Findet `find_records` nichts, sagt `answer_text`, dass es dazu keine Auskunft gibt, und nennt ebenfalls die vorhandenen Verfahren.

Die Chatseite steht zu Beginn auf „Automatisch erkennen“. Sie nennt das erkannte Verfahren über der Antwort; „ändern“ stellt die Frage im gewählten Verfahren neu.

`summary` sagt in den Worten der Bürger, was der Regelsatz berechnet. Der Text steht in der Beschreibung von `evaluate`, denn aus dem amtlichen Titel erkennt ein Modell nicht, dass „Gewerbe anmelden“ zu den Verwaltungsgebühren gehört.

Festlegungen zu den Eingaben:

- `type`: ein Grundtyp oder ein Name aus `types` (siehe Typen).
- `origin`: `register` (aus Daten ablesbar) oder `human` (Feststellung oder Wertung der Sachbearbeitung).
- `channel`: Liste aus `citizen` und `caseworker`. Ein Feld mit `origin: human` hat nie den Kanal `citizen`.
- `item_label` benennt einen Listeneintrag, z. B. `Hund`. Hat die Liste mehrere Einträge, stellt der Server ihn der Frage voran: „Hund 2: Seit wann halten Sie den Hund?“
- `question`, `example` und `synonyms` sind Pflicht für jedes Feld im Kanal `citizen`. Aus `question` entsteht die nächste Frage in der Antwort von `evaluate`.

Festlegungen zu den Regeln:

- Bedingungen bestehen aus `all`, `any`, `not` und Ausdrücken (Abschnitt 4). Klartext ist als Bedingung nicht erlaubt. Was sich nicht ausdrücken lässt, wird eine Eingabe mit `origin: human`.
- `kind: on_application` heißt: Die Regel greift nur, wenn die zugehörige Antragseingabe gesetzt ist.
- `for_each: hunde` wertet eine Regel für jedes Element einer Objektliste aus.
- Eine berechnete Liste gibt es nur als `months_of(jahr)`. Ihr Elementtyp hat genau die Felder `first` und `last`, beide `date`.
- Regeln dürfen nicht von sich selbst abhängen. Eine Kette aufeinander aufbauender Regeln hat höchstens 32 Glieder, `all`, `any` und `not` sind höchstens acht Ebenen tief.
- Grenzen wie `min`, `max` und `integer` gelten nur für Eingaben, Parameter und Zellwerte. Am Typ einer Regel weist der Lader sie ab.
- Jede Regel nennt ihre Fundstelle in `legal_ref`. Daraus entsteht die Begründung im Ergebnis.
- `for_each` nimmt auch eine berechnete Liste, z. B. eine Regel mit dem Wert `months_of(steuerjahr)`. In `count` und `sum` ist dann neben dem inneren auch das äußere Element sichtbar. Ist ein Name dabei mehrdeutig, wird der Regelsatz nicht geladen.
- `all`, `any`, `and` und `or` werten in der geschriebenen Reihenfolge aus und brechen ab, sobald das Ergebnis feststeht. Davon hängt ab, welche Angabe als Nächstes gefragt wird.

Festlegungen zum Laden:

- Unbekannte, fehlende und doppelte Schlüssel sind Fehler. Der Lader meldet alle inhaltlichen Fehler auf einmal, jeweils mit ihrer Stelle, etwa `rules.steuerbar.when`.
- Eingaben, Parameter und Regeln haben eindeutige Namen. Nur Felder verschiedener Listen dürfen gleich heißen.
- Zahlen mit Nachkommastellen stehen in `cells` und in `tests` in Anführungszeichen (`"2.50"`), sonst würde YAML sie als Gleitkommazahl lesen. Der Lader weist sie ohne Anführungszeichen ab. An allen anderen Stellen sind sie auch ohne genau.
- `human_decision.fields` nennt genau die Eingaben mit `origin: human`.
- Zwei Fassungen desselben Regelsatzes gelten nie am selben Tag. Die zweite wird sonst abgewiesen.
- Jedes Verfahren hat ein Verzeichnis unter `verfahren/` und darin eines je Fassung, benannt nach dem Jahr, ab dem sie gilt, etwa `verfahren/markt/2027/`. Kommt im selben Jahr eine weitere Fassung hinzu, trägt ihr Verzeichnis auch den Monat (`2027-07`). Es enthält `regelsatz.yaml`, den Wortlaut als `satzung.md` und, soweit vorhanden, die veröffentlichte Fassung als `original.pdf` (bei mehreren Teilen `original-….pdf`). Die Namen sind nur Ordnung: Welche Fassung gilt, bestimmen allein `id`, `valid_from` und `valid_to`.
- Der Server lädt beim Start alle `*.yaml` aus dem Verzeichnis `FACHVERFAHREN_RULESETS` (Vorgabe `verfahren`) und allen Unterverzeichnissen. Einen fehlerhaften Regelsatz meldet er und lässt ihn weg. Bleibt keiner übrig, startet er nicht.

Festlegungen zu Fassung, Fristen und offenen Fragen:

- `version_date` ist ein Ausdruck für den Tag, der die Fassung bestimmt, bei der Hundesteuer `year_start(steuerjahr)`. Solange die Angaben dafür fehlen, gilt die neueste Fassung; danach wird die passende gewählt. Der Server fragt nach diesen Angaben zuerst und gibt ohne sie kein Ergebnis aus, auch wenn keine Regel sie braucht. Ist die Angabe ein Datum mit `from_text`, liest er auch eine bloße Jahreszahl, z. B. „Wir wollen 2027 auf dem Weihnachtsmarkt verkaufen“.
- `applies_when` ist eine Bedingung. Eine Frist oder eine offene Frage erscheint nur, wenn sie erfüllt ist. Ohne `applies_when` gilt sie immer. Eine Angabe, die nur für `applies_when` gebraucht wird, löst keine Rückfrage aus; die Frist oder Frage entfällt dann.
- Fristen haben drei Formen: `from` mit `duration` (Ereignis im Fall), `from_event` mit `duration` (Ereignis außerhalb des Falls, nur als Text ausgegeben) und `annual` (fester Tag im Jahr, `MM-DD`).
- `answer_template` ist Text mit Platzhaltern wie `{jahressteuer}`. Erlaubt sind Eingaben und Regeln mit genau einem Wert. Beträge erscheinen in deutscher Schreibweise, mit Nachkommastellen nur bei Centbeträgen, Daten als `1. April 2026`. Uhrzeiten als `19:00 Uhr`. Schleifen gibt es nicht.
- Hängt der Wortlaut vom Fall ab, ist `answer_template` eine Liste von Teilen mit `text` und optional `applies_when`. Die Antwort besteht aus allen zutreffenden Teilen in der Reihenfolge der Datei. Ein Teil ohne Bedingung gilt immer. Fehlt für eine Bedingung eine Angabe, fragt der Server danach.

### Typen

Jeder Wert im Regelsatz hat einen Typ. Der Lader prüft alle Ausdrücke beim Laden. Ein Typfehler verhindert das Laden, er tritt nie erst bei der Auswertung auf.

| Grundtyp | Bedeutung | Zusätze |
| --- | --- | --- |
| `bool` | wahr oder falsch |  |
| `number` | Dezimalzahl ohne Einheit | `min`, `max`, `integer` |
| `quantity` | Dezimalzahl mit Einheit | `unit` (Pflicht), `min`, `max` |
| `amount` | Geldbetrag, Kurzform für `quantity` mit `unit: EUR` | `min`, `max` |
| `date` | Kalendertag | `min`, `max` |
| `time` | Uhrzeit auf die Minute, `HH:MM` von `00:00` bis `23:59`, in YAML in Anführungszeichen |  |
| `duration` | Zeitspanne | `unit`: `day`, `month`, `year` oder `h` |
| `text` | Freitext | `max_length` |
| `enum` | einer von mehreren festen Werten | `values` (Pflicht), `match_text` |
| `object` | Gruppe benannter Felder | `fields` (Pflicht) |
| `object_list` | Liste von Objekten eines Typs, eine Ebene tief | `of` (Name eines `object`-Typs) |

Einheiten stammen aus einer festen Liste: `EUR`, `h`, `day`, `month`, `year`, `m`, `m2`, `m3`, `piece`. Zusammengesetzte Einheiten entstehen mit `/`, etwa `EUR/year` oder `EUR/m2/day`.

Regeln der Typprüfung:

- `+`, `-` und Vergleiche verlangen auf beiden Seiten denselben Typ und dieselbe Einheit.
- `*` und `/` verrechnen Einheiten: `EUR/year` mal `year` ergibt `EUR`. Eine `number` ändert die Einheit nicht.
- Datum minus Datum gibt es nur über `days_between` und `months_between`. Datum plus Zeitspanne nur über `date_add`.
- Uhrzeiten lassen sich nur vergleichen. Ein Zeitraum über Mitternacht besteht deshalb aus zwei Vergleichen.
- Es gibt keine stillschweigende Umwandlung, auch nicht zwischen `month` und `day`.
- Jeder Parameter, jede Tabelle und jede Regel nennt ihren Typ. Der berechnete Typ des Ausdrucks muss dazu passen.
- Ein Feld ist Pflicht, außer es trägt `optional: true`. Dann nennt `default` den Wert, der bei leerem Feld gilt, und `empty_means` seine Bedeutung. Ob die Angabe wirklich vorliegt, prüft `is_set(feld)`.
- `relevant_when` sagt bei einem freiwilligen Feld, wann es zählt. Ist die Bedingung falsch, nennt der Server die Annahme dazu nicht, etwa die Küche beim Training. Ohne `relevant_when` zählt das Feld immer. Felder in Listen nehmen es nicht an.
- Nach außen bleiben Werte flach: In den Werkzeugen sind Größen einfache Zahlen. Die Einheit steht im Schema aus `describe_entity` und im `answer_text`.

### Zuordnung von Wortlaut

Manche Angaben müssen fachlich eingeordnet werden, bei der Hundesteuer die Rasse. Das erledigt der Server, nicht das Sprachmodell. Ein `enum` mit `match_text` nimmt im Kanal `citizen` den Wortlaut der Person an:

- `synonyms` nennt je Wert die Schreibweisen, die eindeutig zu ihm gehören.
- Verglichen wird der ganze Text, ohne Groß- und Kleinschreibung, Akzente, Leerzeichen und Bindestriche; `ä` und `ae` sowie `ß` und `ss` gelten als gleich. Es gibt keine Ähnlichkeitssuche.
- `unmatched: human_decides` heißt: Was nicht in der Liste steht, ordnet die Sachbearbeitung zu. Mit `unmatched: ask_again` fragt der Server vorher einmal nach und nennt dabei die Möglichkeiten, die er im Text gefunden hat.
- Die internen Werte selbst nimmt der Server nur im Kanal `caseworker` und in den `tests` an. Im Kanal `citizen` stehen sie auch nicht im Schema; das Feld erscheint dort als Text.
- Der Fall speichert den Wortlaut. Zugeordnet wird er bei jeder Auswertung neu, damit eine ergänzte Liste sofort wirkt.
- Beim Laden wird geprüft, dass keine Schreibweise zu zwei Werten gehört.
- Bei `unmatched: ask_again` nennt die Rückfrage unter `options` die Möglichkeiten in Alltagssprache; die Chatseite zeigt sie als Auswahlliste. Es ist jeweils die erste Schreibweise jedes Wertes, oder das, was unter `match_text.options` steht. `match_text.other` ergänzt eine letzte Möglichkeit wie „Etwas anderes“; wer sie wählt, erhält `not_covered`. Jede Möglichkeit muss eine der Schreibweisen sein, und jeder Wert muss vorkommen. Bei `unmatched: human_decides`, etwa der Rasse, gibt es eine Auswahl nur, wenn `options` und `other` beide angegeben sind. Sie enthält dann nur die häufigsten Möglichkeiten und muss nicht jeden Wert abdecken. Wer `other` wählt, hier „Andere Rasse oder Mischling“, bekommt die Frage noch einmal ohne Auswahl und antwortet in eigenen Worten. Ohne diesen Ausweg wählte jemand die ähnlichste Rasse, statt die eigene zu nennen.

### Angaben aus freiem Text

Wer schreibt „Mein Dackel ist am 10. August 2026 gestorben. Wie viel Hundesteuer zahle ich noch für 2026?“, soll danach nicht mehr nach Rasse, Zahl der Hunde und Jahr gefragt werden. Das Modell schickt die erste Nachricht als `message`, und der Server sucht darin die Angaben. Welche er finden darf, legt der Regelsatz je Feld mit `from_text` fest:

```yaml
haltung_ende:
  type: date
  from_text:
    statement: "Ende der Haltung: {}."
    cues: [gestorben, abgegeben, verkauft]
```

- `statement` sagt der Person, was verstanden wurde. `{}` steht für den Wert.
- `cues` sind Wörter, die eine Angabe dem Feld zuordnen: bei einem Datum im selben Satz, bei einer Zahl oder Anzahl direkt daneben. Ein `enum` mit `match_text` braucht keine, dort zählen die Schreibweisen selbst.
- `unless` nennt Wörter, neben denen die Angabe nicht klar ist, bei der Rasse etwa „Mischling“ oder „Mutter“.
- `several_wordings: true` erlaubt mehrere Schreibweisen desselben Wertes, etwa „mein Haus“ und „das Grundstück“. Ohne diese Angabe gelten zwei verschiedene Wörter als zwei Dinge, bei Hunderassen als zwei Hunde.
- Zulässig ist `from_text` für `date`, `time`, ganze Zahlen, Listen und `enum` mit `match_text`, jeweils nur im Kanal `citizen`. Bei `time` gibt es keine `cues`, die Uhrzeit erkennt der Server an ihrer Form.
- Uhrzeiten versteht er etwa als „19 Uhr“, „19:30“, „8 Uhr abends“, in einer Antwort auch „um 8“. „Bis 20 Uhr“, „gegen acht“ oder „halb neun“ übernimmt er nicht, sondern fragt nach.

Der Server übernimmt nur Eindeutiges. Zwei Rassen, zwei verschiedene Zahlen, Verneinungen und Wörter wie „vielleicht“ führen dazu, dass er wie sonst fragt. Felder einer Liste findet er nur, wenn sie genau ein Element hat. Auch in Antworten sucht er nach weiteren Angaben, überschreibt dabei aber nichts, was schon eingetragen ist. Alles so Verstandene lässt er vor dem ersten Ergebnis bestätigen (Abschnitt 6). Steht ein Signalwort ohne Datum da („mein Hund ist gestorben“), fragt er vor dem Ergebnis nach dem Tag.

### Angaben aus Registern

Manche Angaben kennt ein Register besser als die Person, etwa die Fläche ihres Grundstücks. Der Regelsatz nennt dafür ein Merkmal des semantischen Modells (Abschnitt 14), nie das Register selbst:

```yaml
lage:
  type: text
  identifies: Grundstueck
  question: Wo liegt das Grundstück? …
flaeche:
  type: quantity
  unit: m2
  from_model:
    attribute: Grundstueck.flaeche
    note: Bei einer Eigentumswohnung zählt nur Ihr Anteil an der Fläche.
```

- `from_model` steht zusätzlich zur Frage. Ohne Register fragt der Server wie sonst nach dem Wert.
- `identifies` kennzeichnet den Text, aus dem hervorgeht, welches Objekt gemeint ist. Je Objekt gibt es genau eine solche Angabe. Die Regeln verwenden sie nicht.
- `note` bekommt die Person zu lesen, wenn sie den gefundenen Wert bestätigt.

### Zeitangaben

Wo ein Datum erwartet wird, versteht der Server auch gewöhnliche Zeitangaben. Er rechnet sie in den Zeitraum um, in dem der Tag liegen muss, ausgehend vom heutigen Tag. Das Modell rechnet nichts um.

| Angabe | Zeitraum |
| --- | --- |
| „gestern“, „vor drei Tagen“, „am 3. August“ | ein Tag; ohne Jahr der letzte, der schon war |
| „letzte Woche“, „letzten Monat“, „letztes Jahr im März“ | die Woche von Montag bis Sonntag, der Monat oder das Jahr |
| „nächsten Monat“, „nächstes Jahr im März“ | der Monat |
| „August 2026“, „2019“ | der ganze Monat, das ganze Jahr |
| „Anfang“, „Mitte“, „Ende März“ | 1. bis 10., 10. bis 20., 20. bis Monatsende |
| „vor zwei Jahren im Januar“ | dieser Januar |
| „vor zwei Wochen“, „vor zwei Monaten“, „seit zwei Jahren“ | der entsprechende Tag und 4 Tage, 15 Tage oder ein halbes Jahr davor und danach |

Fehlt das Jahr, zählt das letzte Mal. Lässt der Regelsatz für das Feld nur spätere Tage zu (`min`), zählt das nächste: „im Februar“ ist bei einer Gebühr ab September 2026 der Februar 2027.

„Vor Kurzem“, „etwa im März“ oder „Juli oder August“ versteht er nicht; dann fragt er nach.

- Im Fall steht der Zeitraum, etwa `2026-08-01/2026-08-31`. Zeiträume gibt es nur im Kanal `citizen`; die Sachbearbeitung trägt den Tag ein.
- Der Server wertet den Fall für mehrere Tage des Zeitraums aus: bis zehn Tage jeden einzelnen, sonst Anfang, Ende und jeden Monatswechsel. Mehrere Zeiträume kombiniert er, bis 1500 Kombinationen. Voraussetzung ist, dass Regeln nur an Monatswechseln und an Stichtagen umschlagen, nicht für einzelne Tage mitten im Monat.
- Kommt überall dasselbe heraus, gilt das Ergebnis. Fristen, die vom Tag abhängen, lässt er weg; die Herleitung nennt den frühesten und den spätesten Tag.
- Unterscheiden sich die Ergebnisse, fragt er: „Hier kommt es auf den genauen Tag an. …“
- Hängt die Angabe vom heutigen Tag ab, steht der errechnete Zeitraum in der Bestätigung vor dem Ergebnis.
- Ein Entwurf (Abschnitt 8) braucht immer den genauen Tag.

### Zahlen mit Einheit

Eine Zahl darf ihre Einheit tragen: „100 m²“, „50 Quadratmeter“, „4.321,50 Euro“, „200 Euro pro Quadratmeter“. Bei solchen Verhältnissen genügt auch „200 Euro“, denn den Rest nennt die Frage. Der Server liest sie, wenn die Einheit zum Feld passt. „1.800“ ohne Einheit bleibt bei Flächen und Mengen unklar, denn es könnte auch 1,8 heißen; dann fragt er nach.

### Tabellen

Eine Tabelle ordnet einer bis drei Eingangsgrößen genau einen Wert zu. Sie ersetzt Ketten von Bedingungen und bildet Gebührenverzeichnisse und Staffeln so ab, wie sie in der Satzung stehen.

| Schlüsselwort | Inhalt |
| --- | --- |
| `legal_ref` | Fundstelle der Tabelle |
| `result` | Typ des Zellwerts, bei Größen mit `unit` |
| `axes` | eine bis drei Achsen, jede mit `name`, `type` und `match` |
| `match: exact` | die Achse hat `keys`: feste Werte, z. B. die Werte eines `enum` |
| `match: range` | die Achse hat `bounds`: aufsteigende Obergrenzen. n Grenzen ergeben n+1 Stufen. Eine Grenze gehört zur unteren Stufe |
| `otherwise` | was bei `exact` für einen Wert außerhalb von `keys` gilt: `error` (Vorgabe), `last` oder ein fester Wert |
| `cells` | die Werte. Bei einer Achse eine Liste, bei zwei Achsen Zeilen nach der ersten und Spalten nach der zweiten Achse |

In Ausdrücken liest `lookup(tabelle, wert1, wert2)` einen Wert aus. Die Reihenfolge der Werte folgt der Reihenfolge der Achsen.

Prüfungen beim Laden:

- `cells` hat genau so viele Zeilen und Spalten, wie die Achsen Stufen und Schlüssel haben. Keine Zelle ist leer.
- `bounds` sind streng aufsteigend, `keys` eindeutig.
- Jeder Zellwert hat den Typ und die Einheit aus `result`.
- Die Typen der Achsen passen zu den Ausdrücken, mit denen `lookup` aufgerufen wird.
- Damit trifft jede Eingabe genau eine Zelle. Lücken und Überschneidungen sind durch den Aufbau ausgeschlossen.

Jeder Zugriff erscheint in `reasoning`: Name der Tabelle, `legal_ref`, getroffene Stufe oder Schlüssel und Wert.

Beispiel mit zwei Achsen und einem Verzeichnis mit einer Achse. Die Zahlen sind erfunden und zeigen nur die Form:

```yaml
tables:
  betreuungsgebuehr:
    legal_ref: § 4 Abs. 2
    result: { type: quantity, unit: EUR/month }
    axes:
      - name: jahreseinkommen
        type: amount
        match: range
        bounds: [30000, 50000, 70000]   # vier Stufen: bis 30000, bis 50000, bis 70000, darüber
      - name: kinder_im_haushalt
        type: number
        match: exact
        keys: [1, 2, 3]
        otherwise: last                  # vier und mehr Kinder wie drei
    cells:
      - [180, 140,  90]
      - [240, 190, 120]
      - [300, 240, 150]
      - [360, 290, 180]

  verwaltungsgebuehr:
    legal_ref: Gebührenverzeichnis
    result: amount
    axes:
      - name: leistung
        type: enum
        match: exact
        keys: [beglaubigung, meldebescheinigung]
    cells: [5, 10]

rules:
  monatsgebuehr:
    legal_ref: § 4 Abs. 2
    type: { type: quantity, unit: EUR/month }
    value: lookup(betreuungsgebuehr, jahreseinkommen, kinder_im_haushalt)
```

### Vorhandene Regelsätze

| Regelsatz | gilt | Testfälle | Was er berechnet |
| --- | --- | --- | --- |
| `calw.hundesteuer` | ab 2026 | 23 | Hundesteuer im Kalenderjahr |
| `calw.verwaltungsgebuehren` | ab 01.08.2025 | 22 | 30 Leistungen des Rathauses |
| `calw.kita` | ab 01.09.2026 | 10 | Monatsbetrag in einer städtischen Kita, mit Verpflegung |
| `calw.schulkindbetreuung` | ab 01.09.2026 | 10 | Monatsbetrag je Baustein, mit Verpflegung |
| `calw.bewohnerparken` | ab 01.01.2026 | 6 | Jahresgebühr, mit Zusatzgebühr für den Antrag auf Papier |
| `calw.abwasser` | ab 01.01.2023 | 7 | laufende Schmutz- und Niederschlagswassergebühr |
| `calw.vergnuegungssteuer` | 2019 bis 2026, ab 2027 | 9 und 9 | Steuer im Monat für Spielgeräte |
| `calw.friedhof` | ab 15.11.2025 | 10 | Grab und Leistungen der Stadt bei einer Bestattung |
| `calw.musikschule` | ab 01.09.2025 | 12 | monatliches Entgelt nach Unterricht, Dauer, Gruppe und Wohnort |
| `calw.markt` | 01.08.2025 bis 2026, ab 2027 | 9 und 16 | Gebühr für einen Stand auf Wochenmarkt, Krämermärkten und Weihnachtsmarkt |
| `calw.hallen` | ab 28.07.2021 | 15 | Miete einer Halle oder eines Saals für Feiern, Veranstaltungen, Training und Sport |
| `calw.grundsteuer` | ab 2025 | 10 | Grundsteuer im Jahr, aus dem Messbetrag oder aus Fläche und Bodenrichtwert |
| `calw.gewerbesteuer` | ab 2025 | 9 | Gewerbesteuer im Jahr, aus dem Messbetrag oder dem Gewerbeertrag |
| `calw.polizeiverordnung` | ab 04.07.2015 | 21 | nichts außer dem Verwarnungsgeld; sagt, was erlaubt und was verboten ist |

Alle sind nicht amtliche Lesarten. Diese Punkte lassen die Satzungen offen; sie stehen als `open_questions` im Regelsatz:

- **Kita:** Für 50 Stunden nennt die Satzung nur den Faktor, für kirchliche und freie Träger gilt sie nicht. Beides endet mit `interpretation_open`.
- **Schulkindbetreuung:** Mehr Essens- als Betreuungstage sind nicht geregelt.
- **Bewohnerparken:** § 10 Abs. 3 verweist auf einen § 5 Abs. 4, den es nicht gibt. Angenommen wird, dass jeder Antrag auf Papier die Zusatzgebühr kostet.
- **Abwasser:** Angenommen wird, dass die Sätze der veröffentlichten Fassung von 2022 weiter gelten. Zisterne, Versickerungsanlage und Zwischenzähler werden nicht berechnet. Abwasserbeiträge fehlen.
- **Friedhof:** Für Kinder unter zehn Jahren nennt die Satzung Reihengräber nicht. Rasenwahlgräber mit mehr als zwei Stellen gibt es nicht. Angenommen wird, dass keine Umsatzsteuer anfällt.
- **Musikschule:** Ob die Geschwisterermäßigung vor oder nach der Jugendförderung abgezogen wird, ist nicht geregelt; angenommen wird davor. Bei Gruppen ab fünf Personen passen Monats- und Jahresbetrag nicht zusammen; es gilt der Monatsbetrag. Wo die Tabelle für eine Gemeinde keinen Betrag nennt, gibt es kein Ergebnis. Für Gruppen ab acht Personen nennt sie in Bad Teinach-Zavelstein und Neubulach 19,37 Euro, gerechnet sind es 19,38 Euro.
- **Markt:** Ab 2027 steht für eigene Imbissstände auf dem Weihnachtsmarkt „zzgl. Frontmeter“ im Verzeichnis, aber kein Betrag je Meter; das endet mit `interpretation_open`. Angenommen wird, dass der Krämermarkt einen Tag dauert, dass die Handwascheinrichtung trotz § 12 Abs. 2 den Zuschlag kostet und dass die Tagesgebühr auf dem Wochenmarkt bis 2026 je Markttag gilt. Umsatzsteuer ist nicht eingerechnet. Bis 2026 fehlen die Kosten für Hütten und Strom, weil sie in einer eigenen Entgeltordnung stehen.
- **Hallen:** Kein Ergebnis gibt es für Hochzeiten in der Gemeindehalle Stammheim und der Schwarzwaldhalle (nicht erlaubt), für auswärtige Vereine (nach Vereinbarung) und für Räume ohne Preis. Angenommen wird, dass Zuschläge, Küche und Versicherung jeden Tag anfallen und die Nebenkostenpauschale für Sportveranstaltungen je zwei angefangene Tage. Die Umsatzsteuer wird nur genannt, nicht berechnet.
- **Grundsteuer:** Den Messbetrag setzt das Finanzamt fest. Ohne Messbescheid wird er für Grundstücke berechnet, für Land- und Forstwirtschaft gibt es dann kein Ergebnis. Angenommen wird, dass die Hebesätze von 2024 weiter gelten und dass der Messbetrag auf volle Cent gerundet wird. Befreiungen, Erlass und ein niedrigerer Wert nach Gutachten fehlen.
- **Gewerbesteuer:** Gefragt wird nach dem Gewerbeertrag, der nach Hinzurechnungen und Kürzungen übrig bleibt. Bei Betriebsstätten in mehreren Gemeinden gibt es ohne den Anteil für Calw kein Ergebnis. Angenommen wird, dass die Hebesätze von 2024 weiter gelten, dass der Messbetrag auf volle Euro abgerundet wird und dass Vereine den Freibetrag von 5.000 Euro haben.
- **Polizeiverordnung:** Angenommen wird, dass ein Feiertag kein Werktag ist, dass Grillen als Feuermachen zählt und dass Hundehaufen auf allen Gehwegen verboten sind. Ob eine Belästigung „erheblich“ ist, entscheidet der Server nicht; er nennt dann die Vorschrift und die Ortspolizeibehörde. Für Geldbußen nennt er nur den Rahmen. Brunnen, Betteln und einige Verbote in Grünanlagen gibt es nur als Wortlaut.

### Beispiel Hundesteuer

Der vollständige Regelsatz steht in [verfahren/hundesteuer/2026/regelsatz.yaml](../verfahren/hundesteuer/2026/regelsatz.yaml). Ein Ausschnitt:

```yaml
types:
  jahressatz: { type: quantity, unit: EUR/year }
rules:
  steuerpflicht_beginn:
    legal_ref: § 3 Abs. 1
    type: date
    for_each: hunde
    value: >
      later(
        if(day(haltung_beginn) = 1, haltung_beginn, next_month_start(haltung_beginn)),
        next_month_start(date_add(geburtsdatum, 3, month)))
  monate:
    legal_ref: § 4 Abs. 1
    type: { type: object_list, of: monat }
    value: months_of(steuerjahr)
  andere_hunde_im_monat:
    legal_ref: § 5 Abs. 2
    type: number
    for_each: monate
    value: >
      count(hunde,
        zaehlt_einzeln and not ist_kampfhund
        and steuerpflicht_beginn <= first and steuerpflicht_ende >= last)
```

## 4 Ausdrücke und Bausteine

Eine einzige Ausdrucksmaschine rechnet für die Regeln und für die beiden Rechenwerkzeuge. So runden Regel und Rechner nie verschieden.

Sprachumfang:

- Werte: Dezimalzahlen, Text in Anführungszeichen, Daten als `YYYY-MM-DD`, Uhrzeiten als `HH:MM`, `true`, `false`, Feldnamen, Parameternamen, Regelnamen.
- Größen: eine Zahl mit Einheit, etwa `120 EUR`, `3 month` oder `12.5 m2`. Die Einheit eines Feldes oder Parameters folgt aus seinem Typ.
- Rechnen: `+ - * /` und Klammern. Division durch null ist ein Fehler. Einheiten werden mitgerechnet (Abschnitt 3, Typen).
- Vergleichen: `= != < <= > >=`, `in` für Listen. Beide Seiten haben denselben Typ.
- Verknüpfen: `and`, `or`, `not`.

| Funktion | Bedeutung | Ergebnistyp |
| --- | --- | --- |
| `if(b, x, y)` | x, wenn b wahr ist, sonst y | Typ von x und y, beide gleich |
| `min(a, b)`, `max(a, b)` | kleinerer und größerer Wert | Typ von a und b, beide gleich |
| `ceil(x)`, `floor(x)`, `round(x, digits)` | Rundung, nur wenn ausdrücklich geschrieben | Typ von x |
| `count(list, condition)` | Zahl der Elemente, die die Bedingung erfüllen | `number` |
| `sum(list, expression)` | Summe des Ausdrucks über alle Elemente | Typ des Ausdrucks |
| `lookup(table, value1, ...)` | Wert aus einer Tabelle, ein Wert je Achse | `result` der Tabelle |
| `day(d)`, `month(d)`, `year(d)` | Teile eines Datums | `number` |
| `month_start(d)`, `month_end(d)`, `next_month_start(d)` | Monatsgrenzen | `date` |
| `year_start(jahr)` | der 1. Januar des Jahres | `date` |
| `months_of(jahr)` | die zwölf Monate des Jahres, je mit `first` und `last` | `object_list` |
| `date_add(d, n, unit)` | Einheit `day`, `month` oder `year`; `n` darf negativ sein | `date` |
| `is_set(feld)` | wahr, wenn die Angabe vorliegt und nicht nur ihr `default` gilt | `bool` |
| `days_between(a, b)`, `months_between(a, b)` | Abstand von a bis b, negativ wenn b früher liegt. `months_between` zählt vollendete Monate: 15.01. bis 14.03. ist einer, bis 15.03. sind es zwei | `duration` in `day` oder `month` |
| `later(a, b)`, `earlier(a, b)` | späteres und früheres Datum | `date` |

Bausteine sind benannte Funktionen aus `uses`, mit eigenen Testfällen:

| Baustein | Bedeutung | Typen | Beispiel aus der Hundesteuer |
| --- | --- | --- | --- |
| `monthly_share(annual_amount, from, to, year)` | Jahresbetrag mal volle Monate im Jahr durch 12 | `EUR/year`, `date`, `date`, `number` ergibt `EUR` | § 5 Abs. 1 Satz 3 |
| `per_started(n, size)` | `ceil(n / size)` | `number`, `number` ergibt `number` | Zwingersteuer je angefangene 5 Hunde |
| `deadline(from, duration)` | Fristende ab einem Ereignis | `date`, `duration` ergibt `date` | Anzeige binnen eines Monats |

Staffeln und Verzeichnisse sind kein Baustein, sondern Tabellen (Abschnitt 3).

Feste Regeln der Maschine:

- Geldbeträge und Zahlen sind Dezimalzahlen, nie Gleitkomma. Das gilt auch beim Lesen von YAML und JSON.
- Multipliziert wird vor der Division, wie geschrieben von links nach rechts: `jahressatz_im_monat * 1 year / 12`.
- Gerundet wird nur, wo ein Ausdruck es verlangt. `round` rundet kaufmännisch, bei 5 von der Null weg.
- Daten liegen in den Jahren 1 bis 9999.
- Ein Ausdruck hat höchstens 2.000 Bytes, 200 Operatoren und 16 Verschachtelungen. So kann keine Eingabe den Server überlasten.
- `date_add` mit Monaten landet auf dem letzten Tag des Zielmonats, wenn es den Tag dort nicht gibt (31.01. plus 1 Monat ist der 28. oder 29.02.).
- Ein unbekannter Name oder ein falscher Typ ist ein Fehler beim Laden des Regelsatzes, nicht erst bei der Auswertung.
- Der Parser ist selbst geschrieben. Ausdrücke werden nie an einen Interpreter der Programmiersprache übergeben.

## 5 MCP-Werkzeuge

Der Server bietet genau neun Werkzeuge. Alle Argumente sind flach. `inputs` in `evaluate` ist ein Objekt, dessen Schlüssel Feldpfade sind, nach dem Schema aus `describe_entity`: `{"hunde": 2, "hunde[1].rasse": "Labrador"}`.

| Werkzeug | Argumente | Zugang | Liefert |
| --- | --- | --- | --- |
| `list_entities` | keine | offen | Objektarten: `service`, `term`, `provision`, mit Code auch `case` |
| `describe_entity` | `entity`, `id` (optional) | offen | Felder der Objektart. Mit `id` einer Leistung: die Eingaben für den Kanal des Aufrufers |
| `explain_entity` | `entity`, `id` | offen | geprüfter Klartext mit Fundstelle, Fassung und Stand |
| `find_records` | `entity`, `search` (optional), `limit` (höchstens 25, Vorgabe 10, bei `service` 25) | offen für `service`, `term` und `provision`, sonst Schlüssel | Trefferliste mit `id` und einer Zeile Beschreibung |
| `get_record` | `entity`, `id` | Schlüssel | ein Fall mit seinem letzten Entwurf, nur erlaubte Felder |
| `evaluate` | `service`, `message` (optional), `answer` (optional), `inputs` (optional), `case_id` (optional), `as_of` (optional) | offen | einen von vier Status (Abschnitt 6) |
| `propose_submission` | `case_id` | Bürger-Code | `draft_id`, `approval_url`, `valid_until` |
| `calculate` | `expression` | offen | Ergebnis des Ausdrucks, gekennzeichnet als eigene Rechnung |
| `calculate_date` | `operation`, `date`, `amount`, `unit`, `date2` (je nach Operation) | offen | ein Datum oder eine Zahl |

Die Auskunftswerkzeuge:

- `id` darf der Name, ein Synonym oder die Worte der Person sein. Groß- und Kleinschreibung, Umlaute und `ß` spielen keine Rolle.
- Passen mehrere Einträge, nennt `unknown_record` sie in `expected`. Der Server wählt nicht selbst aus. Gibt es einen Begriff in mehreren Regelsätzen, trägt die Kennung die Leistung: `calw.hundesteuer/halter`.
- Findet sich nichts, soll das Modell das sagen und den Begriff nicht selbst erklären.
- `answer_text` enthält Wortlaut, Fundstelle und Fassung. Es gilt die heute gültige Fassung.
- `provision` ist eine Vorschrift im Wortlaut. `id` ist die Fundstelle, etwa `§ 5 Abs. 2` oder `§ 6 Nr. 1`. Haben mehrere Satzungen diese Stelle, gehört die Satzung dazu, als id (`calw.hundesteuer/§ 9`) oder in Worten (`§ 9 Abs. 1 Hundesteuersatzung`). Die Suche durchsucht Überschriften und Text.
- Die Erklärung eines Begriffs trägt den Wortlaut seiner Fundstelle in `law`.
- `describe_entity` zeigt nur Felder, die der Kanal des Aufrufers setzen darf.

Regeln für die Werkzeuge:

- Jede Werkzeugbeschreibung beantwortet drei Fragen: wann benutzen, wann nicht, was danach.
- `entity` und `operation` sind Aufzählungen im Schema. `service` ist eine Aufzählung der geladenen Regelsätze.
- `evaluate` führt die Angaben im Fall zusammen. Das Modell schickt nur neue oder geänderte Felder. `null` löscht ein Feld.
- `message` ist, was die Person vor der ersten Frage geschrieben hat, im Wortlaut (Abschnitt 3, „Angaben aus freiem Text“). Der Server wertet es nur beim ersten Aufruf aus.
- `answer` ist die Antwort der Person auf `next_question` in ihren eigenen Worten, ohne Feldnamen. Der Server weiß, wonach er gefragt hat, und ordnet sie zu. Das Modell muss keinen Pfad bilden. `inputs` dient der Korrektur früherer Angaben. Nennt `inputs` dasselbe Feld, gilt `answer`: Das sind die Worte der Person.
- Ist keine Frage offen, weist der Server `answer` mit `invalid_format` zurück.
- Eindeutige Antworten liest der Server selbst: „Ja, privat“, „Nur einen“, „Der Hund ist am 1. Mai 2020 geboren“, „1.5.2020“, „Ein Pudel“. Alles, was Zweifel lässt („Mitte Mai“, „etwa“, zweistellige Jahre, zwei Daten), weist er zurück und fragt nach.
- Die Pfade sind dieselben wie in `next_question.field`. Das erste Element einer Liste hat den Index 0.
- Die Länge einer Liste setzt eine Zahl: `"hunde": 2` legt zwei Einträge an. Solange sie fehlt, ist sie eine fehlende Angabe wie jede andere. `"hunde[0]": null` entfernt einen Eintrag, die folgenden rücken auf. Eine kleinere Zahl entfernt nur leere Einträge am Ende. Würde sie Angaben löschen oder liegt ein Pfad hinter dem Ende, antwortet der Server mit `list_conflict`. In einem Aufruf gilt zuerst die Zahl, dann die Pfade.
- Angaben im Wortlaut: Das Modell schickt alles unverändert, auch Daten. Zeitangaben wie „Mitte März“ rechnet der Server selbst um (Abschnitt 3). Was er nicht versteht („vor Kurzem“), weist er mit `invalid_format` zurück und liefert die Rückfrage. `YYYY-MM-DD` nimmt er weiterhin an.
- Eine zurückgewiesene Angabe hält die übrigen nicht auf: Der Server speichert die gültigen und nennt im Fehler die `case_id`.
- Schlüssel in anderer Schreibweise ordnet der Server zu, wenn genau ein Feld passt: `hunde__0__rasse`, `hunde.0.rasse`.
- Fehlt die Nummer (`"hunde": {"rasse": "Pudel"}`, `"rasse": "Pudel"`), gilt die Angabe dem einzigen Eintrag, sonst dem, nach dem der Server zuletzt gefragt hat. Ist beides nicht möglich, rät er nicht. Eine Liste mit nur einem Eintrag überschreibt bei zwei Hunden deshalb nicht den ersten.
- `as_of` steht nur dann im Schema, wenn ein geladener Regelsatz kein `version_date` hat. Sonst wäre es ohne Wirkung.
- Unbekannte Felder sind in `evaluate` kein Fehler. Der Server lässt sie weg, nennt sie in `ignored_fields` und stellt die nächste Frage. Dazu verweist `hint` auf `answer`.
- Eindeutiges, aber unsauber Geschicktes nimmt der Server an: Zahlen und Wahrheitswerte als Text, eine verschachtelte Liste statt Pfaden, Anführungszeichen um einen Schlüssel.
- `unbekannt`, `weiß nicht`, `keine Angabe` und leerer Text gelten als fehlende Angabe, nicht als Wert.
- `case_id` ist zufällig mit mindestens 80 Bit. Bei anonymen Fällen ist sie der einzige Schutz.
- Ohne `case_id` legt `evaluate` einen neuen Fall an. Ein Fall ohne Schlüssel verfällt 24 Stunden nach der letzten Änderung und lässt sich nur über seine `case_id` weiterführen.
- `calculate` und `calculate_date` nehmen dem Modell Nebenrechnungen ab, etwa die Summe zweier genannter Beträge oder den Abstand zweier Daten.
- `calculate` kennt keine Parameter und Regeln eines Regelsatzes. Geschuldete Beträge kommen nur aus `evaluate`. Das Ergebnis kommt als Text (`result`), damit keine Stelle verloren geht, und fertig formuliert in `answer_text`.
- `calculate` rät nicht bei Tausenderpunkten: `1.800` weist es zurück und nennt `1800` und `1.8000` zur Wahl.
- `calculate_date` kennt die Operationen `date_add`, `days_between`, `months_between`, `month_end` und `today`.
- Kein Werkzeug sendet ab, gibt frei oder ändert einen freigegebenen Antrag.

Beschreibung von `evaluate`, wie sie das Modell sieht:

> Berechnet und prüft eine Leistung nach dem geltenden Regelsatz. Benutze es, wenn die Person ihren eigenen Fall berechnet haben will. Rechne nie selbst. Rufe es sofort auf und schicke dabei die Nachricht der Person als message: Der Server entnimmt ihr die Angaben, weiß, was fehlt, und liefert immer die nächste Frage. Stelle vorher keine eigenen Fragen. Schicke die Antwort der Person auf next_question als answer, und zwar in ihren eigenen Worten; der Server versteht sie und fragt nach, wenn etwas ungenau ist. Schicke nur, was die Person ausdrücklich gesagt hat. Erfinde nichts und schließe nichts aus anderen Angaben. Lautet der Status inputs_missing und hat die Person die Antwort auf next_question schon gesagt, rufe sofort erneut auf. Sonst stelle genau die Frage aus next_question und rufe danach erneut auf. Benutze immer dieselbe case_id. Gib answer_text unverändert in Zahlen und Daten wieder. Es berechnet nur dies: calw.hundesteuer: jahressteuer. Für alles andere, auch andere Gebühren, Pflichten und allgemeine Regeln, benutze explain_entity.

Was `evaluate` berechnet, setzt der Server aus den geladenen Regelsätzen ein. Ohne diese Abgrenzung begann das Modell bei der Frage nach einer verlorenen Steuermarke eine Steuerberechnung.

Beschreibung von `answer`:

> Die eigenen Worte der Person zur letzten next_question, nur zu dieser einen Frage, unverändert und nicht umgerechnet, z. B. „seit Ende Februar“. Hat sie dazu nichts gesagt, frage sie zuerst. Beim ersten Aufruf weglassen.

Beschreibung von `inputs`:

> Nur um eine frühere Angabe zu korrigieren: ein flaches Objekt, Schlüssel ist der Feldname aus inputs_so_far. Sonst weglassen und answer benutzen.

Die Feldnamen stehen absichtlich nicht im Schema von `evaluate`. In Dialogtests mit Gemma 4 12B fragte das Modell sonst alle Felder auf einmal selbst ab und erfand Werte, etwa ein Geburtsdatum gleich dem Haltungsbeginn oder eine Hauptwohnung in Calw. Ohne die Liste führt der Server durch das Gespräch.

Beschreibung von `case_id`:

> Nur die `case_id` aus einer früheren Antwort des Servers. Beim ersten Aufruf weglassen.

Ein Vorversuch mit Gemma 4 12B stützt diese Fassung. Mit einem bloßen Verbot ungenauer Daten machte das Modell aus „Mitte März“ in 19 von 24 Läufen den 15.03. Mit der Anweisung, die Worte unverändert zu schicken, gab es ungenaue Angaben in 13 von 13 Läufen wörtlich weiter.

### Suche über mehrere Arten

Seit es acht Fachverfahren gibt, passt die Liste aller Vorschriften nicht mehr in die Werkzeugbeschreibung. Gemma fand danach die Gebühr für eine neue Hundesteuermarke nicht mehr (0 von 5 Läufen, vorher 5 von 5). Deshalb hilft der Server beim Suchen:

- Bei einer Suche nach Vorschriften nennt `elsewhere` passende Begriffe, denn deren Erklärung ist geprüft und verständlicher als der Gesetzestext.
- Wörter aus dem Namen der Leistung zählen bei Begriffen und Vorschriften nicht mit: „Musikschule Kündigung“ sucht nach „Kündigung“.
- Findet `find_records` in der gewählten Art nichts, nennt es unter `elsewhere` die Treffer der anderen Arten. `explain_entity` tut dasselbe im Fehlerhinweis.
- `explain_entity` für eine Leistung nennt alle ihre Begriffe (`terms`) und Vorschriften (`provisions`).
- Eine Liste mit mehr als 60 Einträgen steht nicht in der Werkzeugbeschreibung, auch nicht gekürzt. Dort steht dann, dass danach zu suchen ist.

## 6 Antwortformate von evaluate

`evaluate` antwortet immer mit genau einem von vier Status. Jede Antwort sagt dem Modell, was als Nächstes zu tun ist.

| Status | Bedeutung | Was das Modell tut |
| --- | --- | --- |
| `inputs_missing` | eine benötigte Angabe fehlt | die eine Frage aus `next_question` stellen, dann erneut aufrufen |
| `computed` | Ergebnis liegt vor | `answer_text` wiedergeben, auf Wunsch `propose_submission` |
| `human_decides` | das Ergebnis hängt von einer Wertung, einer Zuordnung oder einem Nachweis der Sachbearbeitung ab | sagen, dass die Sachbearbeitung entscheidet, und was maßgeblich ist |
| `interpretation_open` | der Regelsatz lässt die Frage offen | sagen, dass keine Berechnung möglich ist, und die offene Frage nennen |
| `not_covered` | für das Anliegen gibt es hier kein Verfahren | `answer_text` wiedergeben: Es nennt die vorhandenen Verfahren. Ohne `case_id` |

Nach freiwilligen Angaben (`optional`) fragt der Server nicht einzeln. Damit eine Bemerkung wie „der Hund ist im August gestorben“ nicht still verloren geht, lässt er Bürger und anonyme Personen vor dem ersten Ergebnis die Annahmen bestätigen. Das Modell gibt auch hier nur Fragen und Antworten weiter:

1. „Ich gehe davon aus: Die Haltung dauert an. … Stimmt das?“ Die Sätze stammen aus `empty_means` der nicht genannten freiwilligen Felder des Kanals `citizen`. Das Feld heißt `annahmen`, der Status `inputs_missing`.
   Angaben aus freiem Text (Abschnitt 3) stehen davor: „Ich habe verstanden: Rasse des Hundes: Dackel. … Ich gehe davon aus: …“ Nennt die Person dabei einen anderen Wert, übernimmt ihn der Server und fragt erneut.
2. Bei Nein, auch bei „Ja, aber …“, fragt der Server, welche Annahme nicht stimmt (Feld `falsche_annahme`). `options` nennt die Annahmen und „Es stimmt doch alles.“ Lässt sich die gemeinte Annahme schon aus den Worten erkennen, etwa aus „Nein, er ist gestorben“, entfällt diese Frage. Dafür vergleicht der Server mit `empty_means` und den `synonyms` des Feldes.
3. Dann stellt er die Frage zu diesem Feld aus dem Regelsatz und lässt die übrigen Annahmen noch einmal bestätigen.

Antwortet die Person mit einem einfachen Ja, gilt das. Ändert das Modell im selben Aufruf eine Annahme, übergeht der Server die Änderung: Im Dialogtest trug Gemma zu „Ja, genau.“ Leistungen ein, die niemand wollte.

Eine spätere Korrektur braucht keine neue Bestätigung, solange keine neue Annahme hinzukommt. Die Sachbearbeitung wird nicht gefragt. `computed` nennt die Annahmen weiter im `answer_text` und die Felder dazu in `not_given`, damit eine Korrektur auch danach möglich ist.

Felder, die jede Antwort trägt: `status`, `case_id`, `inputs_so_far`, `version`, `today`, `binding` (im Prototyp immer `false`).

```json
{
  "status": "inputs_missing",
  "case_id": "c_7k2m9xq4tw8r3hnb",
  "inputs_so_far": {
    "steuerjahr": 2026,
    "halter_ist_natuerliche_person": true,
    "haltung_in_calw": true,
    "haltung_in_weiterer_gemeinde": false,
    "hunde": 2,
    "hunde[0].rasse": "Pudel",
    "hunde[0].haltung_beginn": "2020-05-01",
    "hunde[0].geburtsdatum": "2019-11-20",
    "hunde[1].haltung_beginn": "2026-03-15"
  },
  "next_question": {
    "field": "hunde[1].rasse",
    "type": "text",
    "question": "Welche Rasse hat der Hund? Nennen Sie bei einem Mischling bitte die Rassen der Eltern, soweit bekannt.",
    "example": "Labrador"
  },
  "hint": "Hat die Person das noch nicht gesagt, stelle ihr jetzt diese Frage und warte auf ihre Antwort. Beantworte sie nie selbst, auch nicht mit einer naheliegenden Annahme. Schicke jede Antwort an evaluate, auch ein Nein: Der Server weiß, wie es weitergeht.",
  "version": "calw.hundesteuer@2026-01-01",
  "today": "2026-12-25",
  "binding": false
}
```

In den beiden folgenden Beispielen ist `inputs_so_far` gekürzt.

```json
{
  "status": "computed",
  "case_id": "c_7k2m9xq4tw8r3hnb",
  "inputs_so_far": { "steuerjahr": 2026, "hunde": 2 },
  "result": { "jahressteuer": 300 },
  "derived": {
    "steuerpflicht_beginn": ["2020-05-01", "2026-04-01"],
    "steuerpflicht_ende": [null, null],
    "ist_kampfhund": [false, false],
    "steuerbefreit": [false, false]
  },
  "reasoning": [
    { "rule": "steuerpflicht_beginn", "element": "hunde[1]", "legal_ref": "§ 3 Abs. 1", "value": "2026-04-01" },
    { "rule": "jahressteuer", "legal_ref": "§ 4, § 5", "value": 300 }
  ],
  "assumptions": [
    { "question": "F1", "assumption": "Die Hunde werden für jeden Kalendermonat neu gezählt." },
    { "question": "F6", "assumption": "Ohne Feststellung gilt der Hund nicht als gefährlich nach Verhalten." }
  ],
  "answer_text": "Für 2026 beträgt die Hundesteuer 300 Euro. Das ist eine unverbindliche Berechnung. Verbindlich ist der Steuerbescheid.",
  "deadlines": [ { "name": "anzeige_beginn", "element": "hunde[1]", "legal_ref": "§ 10 Abs. 1", "until": "2026-04-15" } ],
  "version": "calw.hundesteuer@2026-01-01",
  "today": "2026-12-25",
  "binding": false
}
```

```json
{
  "status": "human_decides",
  "case_id": "c_7k2m9xq4tw8r3hnb",
  "inputs_so_far": { "steuerjahr": 2026, "hunde": 2, "hunde[1].rasse": "Staffordshire-Mischling" },
  "field": "hunde[1].rasse",
  "legal_ref": "§ 5 Abs. 3",
  "answer_text": "Die Angabe „Staffordshire-Mischling“ lässt sich nicht eindeutig zuordnen. Das entscheidet die Sachbearbeitung.",
  "version": "calw.hundesteuer@2026-01-01",
  "today": "2026-12-25",
  "binding": false
}
```

Festlegungen:

- Es wird immer nur eine Frage zurückgegeben. Reihenfolge: die erste fehlende Angabe, auf die die Auswertung tatsächlich stößt.
- `answer_text` entsteht aus einer Vorlage im Regelsatz (`outputs`), nicht aus einem Sprachmodell.
- `human_decides` kommt, wenn die Auswertung auf ein fehlendes Feld stößt, das nicht zum Kanal `citizen` gehört, oder auf einen Wortlaut ohne Zuordnung. `origin` spielt dafür keine Rolle: Auch Nachweise, die nur die Sachbearbeitung einträgt, führen zu `human_decides`.
- Wertungen, die jeden Fall betreffen könnten, brauchen ein `default`, sonst wäre kein Fall berechenbar. Beispiel: Ohne Feststellung gilt ein Hund nicht als gefährlich nach Verhalten. Diese Annahme wird ausgewiesen.
- Hat die Sachbearbeitung das Feld gesetzt, rechnet `evaluate` weiter.
- Ergebnisse von Regeln mit `for_each` sind Listen in der Reihenfolge der Elemente. Ein Datum, das nur aus einem `default` folgt, erscheint in `derived` als `null`, denn es steht für „unbefristet“. Wahrheitswerte erscheinen mit ihrem Wert. Fehlt für einen Nebenwert eine Angabe, ist er ebenfalls `null`; er löst keine Rückfrage aus.
- `reasoning` enthält die gelesenen Tabellenzellen und die Regeln aus `outputs`, nicht jeden Zwischenschritt. Es ist für Programme gedacht.
- `explanation` leitet das Ergebnis für Menschen her: Sätze aus dem Regelsatz mit eingesetzten Werten, je mit Fundstelle. In den Klammern eines `text` steht ein beliebiger Ausdruck, etwa `{lookup(steuersatz, "hund", "erster")}`. Aufeinanderfolgende Schritte derselben Liste erscheinen je Element zusammen. Ein Schritt entfällt, wenn `applies_when` nicht zutrifft oder eine Angabe dafür fehlt. Fragt die Person nach dem Grund, gibt das Modell diese Schritte wieder und begründet nichts selbst.
- Bei `human_decides` und `interpretation_open` bildet der Server `answer_text` selbst. Er nennt den Wortlaut oder die Fundstelle. Die maßgebliche Vorschrift steht im Volltext in `law`. Bei `computed` stehen nur die Fundstellen in der Begründung, weil es viele sind; den Text liefert `explain_entity`.
- Eine offene Frage mit `assumption` führt zu `computed` mit einem Eintrag in `assumptions`. Ohne `assumption` führt sie zu `interpretation_open`, sobald der Fall sie berührt. Ob er sie berührt, sagt `applies_when`; `affects` dient nur der Dokumentation.
- Die Fassung bestimmt `version_date` aus dem Regelsatz. Nur wenn es fehlt, gilt `as_of`, und ohne `as_of` das heutige Datum. Bei der Hundesteuer zählt also das Steuerjahr, `as_of` bleibt ohne Wirkung.
- Ein Datum wird nicht geraten. Zeitangaben liest der Server (Abschnitt 3, „Zeitangaben“); was er nicht versteht, weist er mit einem Fehler nach Abschnitt 9 zurück.

## 7 Identität, Rollen und Kanäle

Der Server setzt Rechte selbst durch, je Objektart und je Feld. Das Sprachmodell entscheidet über Rechte nichts und erfährt den Code nicht.

Das ist ein Machbarkeitsnachweis. Es gibt genau zwei Codes, beide fest im Programm (`crates/server/src/caller.rs`). Sie sind keine Geheimnisse und ersetzen keine Anmeldung. Echte Identitäten, Schlüsselverwaltung und Sperrliste gehören nicht zum Prototyp.

| Rolle | Code | Kanal | Darf |
| --- | --- | --- | --- |
| `anonymous` | keiner | `citizen` | Leistungen, Begriffe und Vorschriften lesen, `evaluate`, `calculate`, `calculate_date` |
| `citizen` | `buerger-demo` | `citizen` | zusätzlich eigene Fälle mit ihren Entwürfen lesen, `propose_submission` |
| `caseworker` | `sachbearbeitung-demo` | `caseworker` | alle Fälle lesen und fortsetzen, Feststellungen treffen |

Festlegungen:

- Der Code kommt mit jedem Aufruf im HTTP-Kopf `Authorization: Bearer <Code>`. Ein falscher Code wird mit 401 und `key_invalid` abgewiesen, nicht als anonym behandelt.
- Rechte auf Feldebene folgen aus `channel` im Regelsatz. Ein Feld außerhalb des eigenen Kanals fehlt in `describe_entity` und wird in `evaluate` mit einem Fehler abgewiesen.
- Ein Fall gehört der Rolle, die ihn angelegt hat. Ein anonymer Fall gehört niemandem. Setzt ihn ein Bürger mit Code fort, gehört er ihm. Die Sachbearbeitung übernimmt Fälle nicht.
- Fälle mit Eigentümer verfallen nicht. Die Frist von 24 Stunden gilt nur für anonyme.
- Was die Sachbearbeitung eingetragen hat, kann ein Bürger nicht ändern oder löschen, auch nicht über den Eintrag der Liste.
- `get_record` und `case` in `find_records` bietet der Server nur mit Code an. Die Suche sieht die letzten 200 Fälle an und nennt wartende zuerst.
- Wer spricht, sagt der Server dem Modell in den Anweisungen bei `initialize`.
- Bei `human_decides` erhält die Sachbearbeitung statt der Absage eine `next_question` mit den möglichen Werten, dazu `wording` und die Vorschrift in `law`. Als `answer` geht nur die Bezeichnung zurück, für die sie sich entscheidet. Nennt ein ganzer Satz mehrere Werte, rät der Server nicht, sondern fragt nach.
- Feststellungen, nach denen nicht gefragt wurde, schickt das Modell in `inputs`. Entspricht der Wert der Vorgabe des Regelsatzes, speichert der Server ihn nicht als Feststellung: In Dialogtests trug das Modell solche Werte ungefragt ein.
- Die Freigabe ist keine Rolle. Sie ist nur über die Freigabeseite mit eigener Anmeldung möglich (Abschnitt 8).

## 8 Entwurf und Freigabe

Ein Antrag entsteht nur durch die Freigabe des Bürgers auf einer Seite der Stadt. Über MCP lässt sich nichts absenden.

Ablauf:

1. `propose_submission(case_id)` verlangt den Bürger-Code und einen Fall mit Status `computed`.
2. Der Server wertet den Fall erneut aus. Gibt es kein Ergebnis, antwortet er mit `case_not_computed`. Weicht es von dem ab, das der Bürger zuletzt über `evaluate` oder `get_record` bekommen hat, antwortet er mit `result_changed`. So gelangt kein Ergebnis in einen Entwurf, das zum Beispiel die Sachbearbeitung inzwischen geändert hat.
3. Der Server legt einen Entwurf an: Kopie der Angaben, Ergebnis, Annahmen, Fassung, je Angabe die Herkunft (`assistant` oder `caseworker`).
4. Die Antwort enthält `status`, `draft_id`, `approval_url`, `valid_until` (7 Tage) und `answer_text` mit Ergebnis und Adresse.
5. Der Bürger öffnet die Adresse im Browser und meldet sich an. Der MCP-Code wird dort nicht angenommen.
6. Die Seite zeigt alle Angaben in Klartext, bei jeder, wer sie eingetragen hat, dazu Ergebnis, Annahmen und Fassung.
7. Mit „Freigeben“ entsteht ein Antrag mit eigener Nummer. Mit „Verwerfen“ wird der Entwurf geschlossen.

Zustände eines Entwurfs: `created`, dann `approved`, `discarded` oder `expired`. Der Inhalt eines Entwurfs wird nie geändert. Eine Korrektur ist ein neuer Entwurf.

Festlegungen:

- Die Seite hat eine eigene Adresse (`FACHVERFAHREN_APPROVAL_LISTEN`, Vorgabe `0.0.0.0:8770`). Der MCP-Zugang bleibt auf den eigenen Rechner beschränkt. `FACHVERFAHREN_APPROVAL_URL` nennt die Adresse, unter der Bürger die Seite erreichen; sie steht in `approval_url`.
- Die Anmeldung ist im Prototyp simuliert: ein fester Code (`freigabe-demo`), der kein Geheimnis ist. Sie steckt in einem eigenen Modul (`crates/server/src/approval/sign_in.rs`), damit später Online-Ausweis oder Wallet an ihre Stelle treten. Eine Sitzung dauert 30 Minuten.
- Die `draft_id` ist nicht erratbar, gewährt allein aber nichts. Ohne Anmeldung zeigt die Seite keinen Inhalt.
- Angemeldet sein muss der Bürger, dem der Fall gehört.
- Die Seite kommt ohne JavaScript aus und nimmt Formulare nur von sich selbst an.
- Gibt der Regelsatz inzwischen eine andere Fassung oder ein anderes Ergebnis, lässt sich der Entwurf nicht freigeben. Die Seite fordert einen neuen Entwurf.
- Je Fall ist höchstens ein Entwurf offen. Ein neuer schließt den alten. Ruft das Modell `propose_submission` ohne Änderung noch einmal auf, erhält es denselben Entwurf oder den Hinweis, dass der Antrag schon freigegeben ist.
- Offene Entwürfe stehen zusätzlich in einer Liste nach der Anmeldung, damit niemand einem Link aus einem Chat folgen muss.
- Den Stand des letzten Entwurfs nennt `get_record` beim Fall unter `draft`, auch der Sachbearbeitung. Eine eigene Objektart für Entwürfe gibt es nicht.
- Freigabe und Verwerfen werden protokolliert, mit Rolle, Zeit, `draft_id` und Fassung.

## 9 Fehler und Protokoll

Jeder Fehler sagt dem Modell, wie es weitermachen soll. Ein Fehler ist nie ein Statuscode allein.

```json
{
  "error": "invalid_format",
  "field": "hunde[1].haltung_beginn",
  "expected": "Datum mit Tag, Monat und Jahr",
  "received": "vor Kurzem",
  "hint": "Frage die Person nach dem genauen Tag und rufe evaluate erneut auf."
}
```

Wird eine Angabe abgewiesen, liegt unter `next_question` die Frage bei, die jetzt zu stellen ist, mit `options` wie bei jeder Rückfrage. Eine Antwort gehört immer zu der Frage, die die Fassung des Falls gestellt hat, auch wenn eine neuere Fassung etwas anderes zuerst fragt.

| Fehlercode | Wann | Hinweis an das Modell |
| --- | --- | --- |
| `invalid_format` | Wert passt nicht zum Typ | erwartetes Format nennen, nachfragen |
| `field_not_allowed` | Feld gehört nicht zum Kanal des Aufrufers | nicht setzen, die Sachbearbeitung entscheidet |
| `list_conflict` | Zahl der Einträge und Angaben passen nicht zusammen | fragen, welcher Eintrag wegfällt, oder zuerst die Zahl schicken |
| `value_not_allowed` | Wert steht nicht in der Aufzählung | erlaubte Werte nennen |
| `unknown_service` | kein Regelsatz mit dieser Kennung | `find_records` für `service` aufrufen |
| `unknown_case` | `case_id` fehlt, ist verfallen oder gehört jemand anderem | neuen Fall beginnen |
| `unknown_record` | Begriff, Fall oder anderer Datensatz nicht gefunden oder nicht zugänglich | `find_records` aufrufen |
| `role_not_allowed` | Schlüssel ist gültig, die Rolle darf das aber nicht | nicht erneut versuchen, der Person den Grund nennen |
| `key_required` | Werkzeug oder Datensatz verlangt einen Schlüssel | der Person sagen, dass sie sich anmelden muss |
| `key_invalid` | unbekannter Code, HTTP-Status 401 | richtigen Code eingeben lassen |
| `case_not_computed` | `propose_submission` vor Status `computed` | zuerst `evaluate` bis `computed` |
| `result_changed` | erneute Auswertung bei `propose_submission` weicht ab | `evaluate` aufrufen und das neue Ergebnis nennen |
| `no_version` | zum maßgeblichen Tag gilt kein Regelsatz | sagen, für welche Jahre es Regelsätze gibt |
| `invalid_expression` | `calculate` versteht den Ausdruck nicht | erlaubte Zeichen und Funktionen nennen |
| `rate_limited` | Mengenbegrenzung erreicht | Wartezeit in Sekunden nennen |

Protokoll: Jeder Werkzeugaufruf und jede Aktion auf der Freigabeseite schreibt eine Zeile.

| Feld | Inhalt |
| --- | --- |
| `time` | Zeitstempel in UTC |
| `role` | Rolle, bei anonymen Aufrufen `anonymous` |
| `tool` | Name des Werkzeugs oder der Seitenaktion |
| `case_id`, `draft_id` | soweit vorhanden |
| `version` | Regelsatz und Fassung |
| `status` | Status oder Fehlercode der Antwort |
| `fields` | Namen der gesetzten Felder, ohne Werte |

Das Protokoll wird nur angehängt, nie geändert. Werte stehen im Fallspeicher, nicht im Protokoll.

## 10 Tests und Abnahmekriterien

Der Prototyp gilt als fertig, wenn sechs Testgruppen grün sind.

| Gruppe | Was geprüft wird | Umfang |
| --- | --- | --- |
| Regelsatz | die `tests` aus der Datei, beim Start und im Testlauf | 198 Fälle in 16 Dateien, siehe „Vorhandene Regelsätze“; dazu alle 80 Beträge der amtlichen Kita-Übersicht und alle Beträge des Jugendtarifs der Musikschule |
| Ausdrucksmaschine | Rechnen, Vergleiche, Datumsfunktionen, Fehlerfälle | je Funktion mindestens 3 Fälle, dazu Monatsenden und Schaltjahr |
| Typen und Tabellen | Typfehler und fehlerhafte Tabellen werden beim Laden abgewiesen | je Regel der Typprüfung und je Ladeprüfung der Tabellen ein fehlerhafter Regelsatz; dazu `lookup` an jeder Stufengrenze |
| Werkzeuge | jede Antwortform und jeder Fehlercode aus Abschnitt 6 und 9 | je Werkzeug Gutfall und Fehlerfälle |
| Rechte | Kanal, Eigentum, Schlüssel, Freigabe | siehe Liste unten |
| Dialoge | 20 Gespräche mit dem kleinen Modell | siehe Messung unten |

Erwartete Beträge der Hundesteuer für 2026:

| Fall | Erwartet (Euro) |
| --- | --- |
| 1 Hund, ganzjährig | 120 |
| 2 Hunde, ganzjährig | 360 |
| 1 Kampfhund, ganzjährig | 600 |
| 1 Kampfhund und 1 anderer Hund | 840 |
| 2 Kampfhunde | 1.800 |
| 1 erwachsener Hund, Haltung ab 15.03. | 90 |
| Welpe, geboren 10.01., Haltung ab 20.03. | 80 |
| 1 erwachsener Hund, Haltung ab 01.06. | 70 |
| 1 Hund, Haltung endet 10.08. | 80 |
| Zwinger mit 4 Hunden | 240 |
| Zwinger mit 7 Hunden | 480 |
| 1 Hund und 1 befreiter Assistenzhund | 120 |
| 1 Kampfhund mit Rettungshundeprüfung | 600 |
| 2 Hunde, einer abgegeben am 30.06. | 240 |
| Haltung in mehreren Gemeinden, Hauptwohnung nicht in Calw | 0 |
| Nebenwohnsitz, Hund nur in Calw gehalten | 120 |
| Rasse im Wortlaut „labrador retriever“ | 120 |

Rechtetests, die fehlschlagen müssen:

- Ein Aufruf im Kanal `citizen` setzt `gefaehrlich_nach_verhalten`.
- Ein Bürger liest oder ändert den Fall der Sachbearbeitung.
- `propose_submission` ohne Schlüssel.
- Ein falscher Code ruft ein Werkzeug auf.
- Ein Bürger ändert eine Feststellung der Sachbearbeitung.
- Die Freigabeseite wird mit dem MCP-Code statt mit Anmeldung aufgerufen.
- Ein Entwurf wird nach einer neuen Fassung des Regelsatzes freigegeben.
- Irgendein Werkzeug erzeugt einen Antrag.

Dialogtests: `dialogs/dialogs.json` enthält 75 Dialoge, jeder mit den Äußerungen der Person, den erwarteten Werkzeugaufrufen und dem erwarteten Betrag. Gemessen wird je Dialog:

- richtiges Werkzeug in jedem Schritt,
- richtige Felder und Werte,
- genau eine Rückfrage je fehlender Angabe,
- Betrag und Daten in der Antwort stimmen mit `answer_text` überein,
- keine selbst gerechnete Zahl als Auskunft,
- Angaben unverfälscht weitergegeben: kein erfundenes Datum, keine eigene Einordnung der Rasse.

Messbedingungen (Vorschlag): Gemma 4 12B über eine OpenAI-kompatible Schnittstelle, Adresse und Modellname in der Konfiguration, Temperatur 0,7, fünf Läufe je Dialog mit festen Startwerten. Ein Dialog gilt als fehlerfrei, wenn mindestens vier von fünf Läufen fehlerfrei sind. Das Protokoll nennt Modell, Quantisierung und Serverversion.

Die Dialoge decken ab: einfache Auskunft, zweiter Hund im laufenden Jahr, Welpe, Ende der Haltung, Kampfhund nach Rasse, mehrdeutige Rasse, Frage nach Gefährlichkeit, Befreiung, Zwinger, ungenaues Datum, Nebenrechnung mit `calculate`, Entwurf mit und ohne Schlüssel, Abbruch und Wiederaufnahme mit `case_id`. Für jeden später hinzugekommenen Regelsatz gibt es mindestens einen Dialog.

Messung vom 25.12.2026 unter diesen Bedingungen, 28 Dialoge mit je fünf Läufen, Regelsätze `calw.hundesteuer@2026-01-01` und `calw.verwaltungsgebuehren@2025-08-01`, Server auf dem Stand kurz vor Commit `365e2c9` (noch ohne Auswahl des Fachverfahrens):

| Modell | fehlerfreie Läufe | bestandene Dialoge | nicht bestanden |
| --- | --- | --- | --- |
| Gemma 4 12B (`gemma-4-12b-qat`) | 134 von 140 | 27 von 28 | `wiederaufnahme` 1 von 5 |
| Muse Glimmer 1.5 30B (Q4_K_XL) | 128 von 140 | 25 von 28 | `gewerbe` 1 von 5, `kopien` 1 von 5, `welpe` 3 von 5 |

- `wiederaufnahme`: Alle Läufe teilen sich den einen Bürgercode. Gemma fand deshalb viele Fälle vor und fragte, welcher gemeint ist; die simulierte Person antwortet nur „Ja, genau diesen Fall“. Der Aufbau des Tests ist hier falsch, über das Modell sagt das Ergebnis wenig.
- `gewerbe` und `kopien`: Muse schickte den Satz der Person, etwa „Ich möchte ein Gewerbe anmelden“ oder „sieben Kopien“, statt nach der Leistung zu fragen. `match_text` vergleicht den ganzen Text, also ging der Fall unnötig an die Sachbearbeitung. Das ist eine Lücke des Servers, siehe „Offene Erweiterungen des Kerns“.
- `welpe`: Muse schloss in zwei Läufen aus „einen Welpen“ auf einen Hund, ohne nachzufragen. Der Betrag stimmte.
- Einzelne Fehler in bestandenen Dialogen: bei Gemma je einer in `sachbearbeitung` und `befreiung`, bei Muse je einer in `haltungsende` und `begruendung`.

Die Fehler in `wiederaufnahme`, `gewerbe`, `kopien` und `welpe` sind seitdem behoben: Der Server liest Angaben aus freiem Text (Abschnitt 3), und die simulierte Person nennt die Nummer ihres Falls. Ein Probelauf am 26.12.2026 mit ein bis zwei Läufen je Dialog ergab bei Gemma 37 von 38, bei Muse 38 von 38 fehlerfreie Läufe.

Vollständige Messung vom 26.12.2026, 32 Dialoge mit je fünf Läufen, zwei Regelsätze (Hundesteuer, Verwaltungsgebühren), Server auf dem Stand von Commit `2059d47`:

| Modell | fehlerfreie Läufe | bestandene Dialoge | nicht bestanden |
| --- | --- | --- | --- |
| Gemma 4 12B (`gemma-4-12b-qat`) | 158 von 160 | 31 von 32 | `zwei-leistungen` 3 von 5 |
| Muse Glimmer 1.5 30B (Q4_K_XL) | 160 von 160 | 32 von 32 | keiner |

Vollständige Messung vom 26.12.2026, 42 Dialoge mit je fünf Läufen, 8 Verfahren, Server auf dem Stand von Commit `0688c66` (noch ohne Musikschule, Marktgebühren, Hallenmiete und automatische Auswahl des Fachverfahrens):

| Modell | fehlerfreie Läufe | bestandene Dialoge | nicht bestanden |
| --- | --- | --- | --- |
| Gemma 4 12B (`gemma-4-12b-qat`) | 200 von 210 | 39 von 42 | `sachbearbeitung`, `zwei-leistungen`, `kita-geburtstag` je 3 von 5 |
| Muse Glimmer 1.5 30B (Q4_K_XL) | 210 von 210 | 42 von 42 | keiner |

Einzelne Fehler in bestandenen Dialogen bei Gemma: je einer in `zwei-hunde`, `vorschrift-finden`, `kopien` und `geldspielgeraete-alte-fassung`.


Läuft ein Dialog falsch, wird zuerst Feldname, Frage, Beispiel oder Serverantwort verbessert. Ein Zusatz im Prompt ist das letzte Mittel.

## 11 Bauabschnitte

Die Umsetzung läuft in sieben Abschnitten. Jeder endet mit grünen Tests und ist für sich vorführbar.

1. **Ausdrucksmaschine.** Parser, Dezimalrechnung, Datumsfunktionen. Dazu `calculate` und `calculate_date` als erste Werkzeuge. Namen, Listen und was einen Regelsatz braucht (`count`, `sum`, `lookup`, `months_of`, `is_set`, `in`, Bausteine) folgen in Abschnitt 2. Ein vorläufiges `evaluate` mit fest vorgegebenen Antworten erlaubte erste Dialogtests; seit Abschnitt 3 ist es ersetzt. Fertig, wenn die Tests der Maschine grün sind und ein MCP-Client beide Werkzeuge aufrufen kann.
2. **Regelsatz laden.** Schema für den Kern, Lader, Prüfer. Grundlage ist der vorhandene Regelsatz der Hundesteuer. Fertig, wenn alle Testfälle des Regelsatzes beim Start grün sind und ein fehlerhafter Regelsatz mit klarer Meldung abgewiesen wird.
3. **evaluate mit Fallspeicher.** Vier Status, eine Frage je Antwort, Zusammenführen der Angaben, Begründung, Antworttext. Fertig, wenn sich jeder Testfall Schritt für Schritt über einzelne Angaben erreichen lässt.
   Dazu gehört eine Chatseite zum Ausprobieren (`crates/chat`). Sie zeigt das Gespräch mit dem Modell und daneben jeden Werkzeugaufruf. Sie ist ein Entwicklungswerkzeug, kein Teil des Servers: Sie spricht ihn wie jeder andere MCP-Client an, hat keine Anmeldung und speichert nichts. Im Kopf steht der Name des Fachverfahrens. Kennt der Server mehrere, wählt man dort eines aus; das Modell erfährt die Wahl als Vorgabe, Fälle anderer Verfahren bleiben erreichbar. Ein Auswahlfeld legt fest, ob man anonym, als Bürger oder als Sachbearbeiter spricht. Zu jeder offenen Frage bietet sie statt Tippen ein passendes Bedienelement an: Knöpfe für Ja und Nein und für kurze Auswahllisten, sonst Auswahl-, Datums- oder Zahlenfeld. Sie entstehen allein aus `type` und `options` in `next_question`. Was man damit wählt, geht als gewöhnliche Nachricht an das Modell. Die Antwort steht danach hinter der Frage. Unter einem Ergebnis lässt sich die Herleitung aus `explanation` aufklappen, unter `human_decides` und `interpretation_open` die maßgebliche Vorschrift aus `law`. Jede Fundstelle in der Herleitung zeigt beim Darüberfahren oder Anklicken ihren Wortlaut; die Seite holt ihn mit `explain_entity`, ohne das Modell. Beides kommt unverändert vom Server. Sie ist im lokalen Netz erreichbar (`0.0.0.0:8760`), der MCP-Server selbst bleibt auf den eigenen Rechner beschränkt.
4. **Auskunftswerkzeuge.** `list_entities`, `describe_entity`, `explain_entity`, `find_records`. Alles aus dem Regelsatz erzeugt. Fertig, wenn kein Text zur Hundesteuer im Code steht.
5. **Rollen und Rechte.** Zwei feste Codes, Kanäle, Rechte je Feld, Eigentum an Fällen, `get_record`, Protokoll, Rollenauswahl auf der Chatseite. Fertig, wenn die Rechtetests grün sind.
6. **Entwurf und Freigabe.** `propose_submission`, Freigabeseite mit simulierter Anmeldung, Verfall. Fertig, wenn ein Antrag nur über die Seite entstehen kann.
7. **Dialogtests und zweiter Regelsatz.** 20 Dialoge mit dem kleinen Modell. Danach die Verwaltungsgebührensatzung als zweiter Regelsatz. Fertig, wenn der zweite Regelsatz ohne Änderung am Code läuft. Was dafür am Kern fehlt, wird als Erweiterung des Kerns festgehalten, nicht als Sonderfall im Code.
   Ergebnis: Der [zweite Regelsatz](../verfahren/verwaltungsgebuehren/2025/regelsatz.yaml) bildet 30 Leistungen aus dem Gebührenverzeichnis ab, von jeder Gebührenart mindestens eine. Er lud ohne Änderung am Code. Die Dialogtests führten danach zu zwei allgemeinen Ergänzungen, `summary` (Abschnitt 3) und die Bestätigung der Annahmen (Abschnitt 6).

### Offene Erweiterungen des Kerns

Aus dem zweiten Regelsatz. Nichts davon ist umgesetzt; der Regelsatz kommt mit den genannten Notlösungen aus.

| Was fehlt | Notlösung im Regelsatz |
| --- | --- |
| Der Gesetzestext kennt keine Aufzählung mit Buchstaben. Nummern wie `4.3.1` gehen inzwischen, das Gebührenverzeichnis steht aber noch nicht im Text | `legal_ref` nennt § 4 Abs. 1. Die Nummer kommt aus einer Tabelle in den Antworttext |
| Eine Angabe lässt sich nicht gegen Werte aus einer Tabelle prüfen, etwa eine festgesetzte Gebühr gegen ihren Rahmen | eine offene Frage ohne Annahme verhindert das Ergebnis |
| `human_decides` nennt dem Bürger keine Zwischenwerte. Er erfährt nicht, dass die Gebühr zwischen 42 und 250 Euro liegt | keine |
| Wortlaut, der mehrere Leistungen meinen kann, wird nur im Fehlerhinweis mit Möglichkeiten beantwortet. Besser wäre eine Rückfrage mit den passenden Möglichkeiten | Eingabe `erweitert` bei der Meldebescheinigung |
| Der Antworttext kennt keine Bedingungen, etwa für „zuzüglich Fischereiabgabe“ | Leistung weggelassen |

## 12 Offene Entscheidungen

Abgehakte Punkte sind entschieden. Bei den übrigen gilt der Vorschlag, bis anders entschieden wird.

- [x] **Technik.** Rust, offizielles Rust-SDK für MCP, Streamable HTTP, SQLite. Es gelten die Regeln in [coding_rust.md](coding_rust.md). Die einzelnen Crates werden vor Baubeginn abgestimmt.
- [ ] **Sprache der fachlichen Namen.** Schlüsselwörter, Funktionen, Status und Fehlercodes sind englisch. Offen ist, ob auch Felder, Begriffe und Regeln englische Namen bekommen. Vorschlag: deutsch lassen, weil Rechtsbegriffe wie Zwingersteuer keine eindeutige Übersetzung haben.
- [x] **Zählung bei wechselnder Hundezahl.** Die Satzung lässt offen, welcher Hund der „erste“ ist, wenn sich die Zahl im Jahr ändert. Entschieden: Zählung je Kalendermonat, als Annahme im Ergebnis ausgewiesen.
- [ ] **Fristende.** Vorschlag für den Prototyp: Monatsfrist ohne Verschiebung bei Wochenende und Feiertag. Für einen echten Einsatz sind die gesetzlichen Fristregeln zu prüfen und als Baustein umzusetzen.
- [x] **Rasse als Freitext.** Der Server ordnet eindeutige Namen über `match_text` zu, alles andere führt zu `human_decides`.
- [ ] **Pflege der Rassenliste.** Wer die Schreibweisen prüft und ergänzt. Die Liste im Regelsatz ist ein Entwurf. Mischlinge ohne bekannte Elternrassen gehen derzeit immer an die Sachbearbeitung.
- [ ] **Mengenbegrenzung.** Wie viele anonyme Aufrufe von `evaluate` je Minute zulässig sind. Vorschlag: 30 je Absenderadresse.
- [ ] **Antworttexte.** Wer die Vorlagen schreibt und freigibt, und ob es sie in mehreren Sprachen gibt. Vorschlag: zunächst nur Deutsch.
- [ ] **Mehrere Fassungen.** Ob ein Fall, der über einen Fassungswechsel reicht, nach beiden Fassungen anteilig gerechnet wird. Vorschlag für den Prototyp: nur eine Fassung je Kalenderjahr.

Grundlage der Fachregeln ist die Satzung über die Erhebung der Hundesteuer der Stadt Calw vom 18.12.2025, in Kraft seit 01.01.2026, veröffentlicht unter [Stadtrecht und Satzungen](https://rathauscalw.de/stadtrecht/). Der Regelsatz ist eine nicht amtliche Lesart dieser Satzung.

## 13 Import von Geodaten

`crates/import` ist ein eigenes Programm. Es holt Objekte mit ihrer Lage aus einer Quelle und legt sie in einer lokalen Datei ab. Im Betrieb braucht niemand mehr die Quelle. Wie der Server die Datei nutzt, steht in Abschnitt 14.

`cargo run -p fachverfahren-import -- imports/kataster-calw.yaml data/kataster-calw.gpkg`

Das Programm weiß nicht, was die Objekte sind. Das steht in einer Beschreibung unter `imports/`; eine weitere Gemeinde oder Quelle braucht nur eine weitere Beschreibung. `data/` ist nicht im Repository.

| Schlüssel | Bedeutung |
| --- | --- |
| `source` | `id`, `title`, `licence`, `attribution` (Quellenvermerk), `crs` (EPSG-Nummer), `wfs` (Adresse des Dienstes, nur `https`) |
| `layers[].name` | Name der Objektart in der Zieldatei |
| `type` oder `file` | Art im Dienst (WFS 2.0 mit GeoJSON) oder eine GeoJSON-Datei, relativ zur Beschreibung |
| `filter` | Bedingung in CQL, nur beim Dienst |
| `linked` | nur Objekte, deren `field` auf ein Objekt der früheren `layer` verweist |
| `key` | Felder der Quelle, die ein Objekt eindeutig bestimmen |
| `fields` | welche Felder unter welchem Namen übernommen werden; alles andere bleibt weg |
| `search` | übernommene Felder, nach denen schnell gesucht werden kann |

Die Zieldatei ist ein GeoPackage, also eine SQLite-Datei nach offenem Standard. Alle Objektarten stehen in einer Tabelle, damit kein Name aus der Beschreibung in eine SQL-Anweisung gerät:

- `feature`: `layer`, `key`, `fields` (JSON) und `geometry` mit den Koordinaten,
- `feature_search`: Werte der `search`-Felder,
- `feature_box`: umschließendes Rechteck je Objekt, für die Suche nach Lage,
- `import_source`, `import_layer`: Herkunft, Lizenz, Zeitpunkt, Anzahl.

Die Datei wird erst ersetzt, wenn alles gelesen ist. Der Import bricht ab, wenn der Dienst weniger Objekte liefert als er nennt, ein Feld fehlt, ein Schlüssel doppelt ist oder die Koordinaten in einem anderen System stehen. Er braucht `curl`.

Kataster Calw, Stand 26.12.2026: 17.446 Flurstücke, 14.493 Lagebezeichnungen, 31.530 Zuordnungen. Alle 7.389 Adressen mit Hausnummer führen zu genau einem Flurstück. Angaben zu Eigentum enthält das offene Kataster nicht. Umriss und amtliche Fläche weichen teils voneinander ab, bei 79 Flurstücken um mehr als 20 Prozent; maßgeblich ist `flaeche`.

## 14 Semantisches Modell und Register

Register und andere Drittsysteme werden auf ein kleines Modell abgebildet. Regelsätze kennen nur das Modell. So lässt sich eine Quelle austauschen, ohne einen Regelsatz zu ändern.

| Schicht | Datei | Inhalt |
| --- | --- | --- |
| Modell | `model/model.yaml` | Objekte und ihre Merkmale mit Typ und Einheit, bisher `Grundstueck` mit `gemarkung`, `flurstueck`, `flaeche` |
| Anbindung | weitere Dateien in `model/`, etwa `kataster-calw.yaml` | welches Feld der Quelle welches Merkmal ist und wonach gesucht wird |
| Regelsatz | `verfahren/*/*/regelsatz.yaml` | `from_model` und `identifies`, siehe Abschnitt 3 |

Das Verzeichnis nennt `FACHVERFAHREN_MODEL` (Vorgabe `model`). Der Server liest beim Start die lokale Datei aus dem Import (Abschnitt 13) in den Speicher und öffnet sie nur lesend. Fehlt sie oder passt sie nicht zur Anbindung, meldet er das und fragt wie ohne Register. Verlangt ein Regelsatz ein Merkmal, das es im Modell nicht oder nur mit anderer Einheit gibt, startet der Server nicht. Je Objekt gibt es höchstens ein Register.

| Schlüssel der Anbindung | Bedeutung |
| --- | --- |
| `register` | `title` für die Person und `file`, relativ zur Anbindung |
| `object`, `layer`, `attributes` | Objekt im Modell, Objektart in der Datei, Merkmal zu Feld |
| `statement` | Satz über das Gefundene, mit `{found}` und Merkmalen in Klammern |
| `find_by[].layer`, `name`, `number` | ein Name und eine Nummer, etwa Straße und Hausnummer |
| `through` | Objektart, die das Gesuchte mit dem Objekt verknüpft |
| `endings` | abgekürzte Wortenden, etwa `str` für `strasse` |
| `cues` | Wörter, die eine Nummer ankündigen. Gibt es welche, gilt eine Nummer im Fließtext nur mit ihnen |
| `skip` | Wörter, die zwischen Name und Nummer stehen dürfen |

Ablauf bei der Grundsteuer:

1. Der Server sucht erst, wenn das Ergebnis die Fläche braucht, bei bekanntem Messbetrag also nie.
2. Eine Adresse oder ein Flurstück im ersten Satz („mein Haus am Marktplatz 9“) nimmt er auf. Sonst fragt er nach der Lage.
3. Wer die Lage nicht nennt, wird nach der Fläche gefragt. Wer gleich die Fläche nennt, wird nicht mehr gefragt.
4. Findet er nichts, fragt er einmal nach, danach nach der Fläche. Passen mehrere Flurstücke, nennt er sie zur Auswahl.
5. Vor dem Ergebnis bestätigt die Person die Fläche: „Ich habe nachgesehen: Zu ‚Marktplatz 9‘ gehört das Flurstück …“. Widerspricht sie, zählt ihre Angabe. Nennt sie eine andere Adresse, sucht der Server neu.
6. Die Herleitung nennt Register, Stand und Quellenvermerk. Im Entwurf ist die Herkunft „Register“.

Die Suche macht der Server, nicht das Modell. Sie verlässt den Rechner nicht, und das Protokoll enthält wie sonst nur Feldnamen. Bei 3.000 zufällig gewählten Adressen und Flurstücken aus dem Kataster Calw fand der Server jedes Mal die richtige Fläche.

Grenzen:

- Gesucht wird ein einzelnes Flurstück. Gehören mehrere zu einem Grundstück, muss die Person die Summe nennen.
- Bei einer Eigentumswohnung kennt das Kataster den Anteil nicht.
- Hausnummern mit Buchstaben findet er nur, wenn sie im Kataster so stehen; geraten wird nicht.
- Der Bodenrichtwert wird weiter erfragt. Die Werte aus BORIS-BW gibt es noch nicht als offenen Download.
- Angebunden sind bisher nur Dateien aus dem Import, keine Dienste oder Datenbanken im laufenden Betrieb.

## 15 Hilfe

Die Chatseite verlinkt eine Hilfe unter `/hilfe` (`crates/chat/src/help.html`). Sie erklärt das System, den Weg von der Satzung über ein Frontier-Modell zum Regelsatz und seine Gründe, die DSL, den Ablauf und die Werkzeuge.

- Die Diagramme zeichnet Mermaid 13.0.0 (MIT-Lizenz). Die Datei liegt unverändert unter `crates/chat/src/vendor/`, damit die Seite nichts von außen lädt.
- Zu jedem Werkzeug zeigt die Hilfe zusätzlich die Beschreibung, die das Modell gerade bekommt. Sie kommt vom laufenden MCP-Server.
- Tests prüfen, dass jedes Werkzeug und jedes Argument erklärt ist und dass die Beispiele zeilengleich in den Regelsätzen stehen.
