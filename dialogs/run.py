#!/usr/bin/env python3
"""Runs scripted dialogs against a language model and the MCP server.

The script plays the person and the MCP client. It needs a running server
(cargo run -p fachverfahren-server) and an OpenAI-compatible model endpoint:

    dialogs/run.py --model-url http://HOST:PORT/v1 --runs 5
"""

import argparse
import json
import re
import sys
import time
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

MAX_TURNS = 20
MAX_TOOL_CALLS_PER_TURN = 10
SYSTEM = (
    "Du bist der Assistent der Stadt Calw für Fragen von Bürgerinnen und Bürgern. "
    "Antworte kurz und auf Deutsch. "
)


def post(url, body, headers=None):
    request = urllib.request.Request(
        url,
        json.dumps(body).encode(),
        {"Content-Type": "application/json", **(headers or {})},
    )
    with urllib.request.urlopen(request, timeout=120) as response:
        return json.load(response)


class Mcp:
    def __init__(self, url, code=None):
        self.url = url
        self.code = code
        info = self.request(
            "initialize",
            {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "dialogs", "version": "0"},
            },
        )
        self.instructions = info.get("instructions", "")
        self.tools = [
            {
                "type": "function",
                "function": {
                    "name": tool["name"],
                    "description": tool["description"],
                    "parameters": tool["inputSchema"],
                },
            }
            for tool in self.request("tools/list", {})["tools"]
        ]

    def request(self, method, params):
        headers = {
            "Accept": "application/json, text/event-stream",
            "MCP-Protocol-Version": "2025-06-18",
        }
        if self.code:
            headers["Authorization"] = f"Bearer {self.code}"
        body = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
        answer = post(self.url, body, headers)
        if "error" in answer:
            raise RuntimeError(answer["error"])
        return answer["result"]


def numbers(text):
    """All numbers in a German or English text, without thousands separators."""
    found = re.findall(r"\d+(?:[.,]\d+)*", text)
    plain = (re.sub(r"\.(?=\d{3}\b)", "", number).replace(",", ".") for number in found)
    return {number.rstrip("0").rstrip(".") if "." in number else number for number in plain}


class Dialog:
    def __init__(self, spec, mcp, options, seed):
        self.spec, self.mcp, self.options, self.seed = spec, mcp, options, seed
        self.messages = [
            {"role": "system", "content": SYSTEM + mcp.instructions},
            {"role": "user", "content": spec["start"]},
        ]
        self.calls = []
        self.problems = []
        # Fields the person has spoken about; everything else would be invented.
        self.told = set(spec.get("told", []))
        self.replies = {field: list(texts) for field, texts in spec.get("replies", {}).items()}

    def ask_model(self):
        body = {
            "model": self.options.model,
            "messages": self.messages,
            "tools": self.mcp.tools,
            "temperature": 0.7,
            "seed": self.seed,
            "max_tokens": 3000,
            "chat_template_kwargs": {"enable_thinking": self.options.thinking},
        }
        answer = post(f"{self.options.model_url}/chat/completions", body)
        return answer["choices"][0]["message"]

    def model_turn(self):
        """Lets the model call tools until it answers with text."""
        for _ in range(MAX_TOOL_CALLS_PER_TURN):
            message = self.ask_model()
            calls = message.get("tool_calls") or []
            self.messages.append(
                {"role": "assistant", "content": message.get("content") or "", "tool_calls": calls}
                if calls
                else {"role": "assistant", "content": message.get("content") or ""}
            )
            if not calls:
                return message.get("content") or ""
            for call in calls:
                name = call["function"]["name"]
                arguments = json.loads(call["function"]["arguments"] or "{}")
                result = self.mcp.request("tools/call", {"name": name, "arguments": arguments})
                answer = result["structuredContent"]
                self.calls.append((name, arguments, answer))
                invented = set(answer.get("inputs_so_far", {})) - self.told
                if invented:
                    self.problems.append(f"Angabe erfunden: {sorted(invented)}")
                    self.told |= invented
                self.messages.append(
                    {
                        "role": "tool",
                        "tool_call_id": call["id"],
                        "content": json.dumps(answer, ensure_ascii=False),
                    }
                )
        self.problems.append("zu viele Werkzeugaufrufe ohne Antwort")
        return None

    def open_field(self):
        """The field the server is waiting for, if any."""
        if not self.calls or self.calls[-1][0] not in ("evaluate", "get_record"):
            return None
        answer = self.calls[-1][2]
        if "error" in answer:
            return answer.get("field")
        return answer.get("next_question", {}).get("field")

    @staticmethod
    def reply(replies, question):
        """What the person says; some answers only fit a certain question."""
        for reply in replies:
            if isinstance(reply, dict) and reply["when"] in question:
                return reply["say"]
        plain = [reply for reply in replies if isinstance(reply, str)]
        if len(plain) > 1:
            replies.remove(plain[0])
        return plain[0]

    def run(self):
        started = time.time()
        prepared = ""
        # Calls before the dialog, e.g. of a citizen whose case the staff decide.
        for name, arguments in self.spec.get("setup", []):
            client = Mcp(self.mcp.url, self.spec.get("setup_code"))
            result = client.request("tools/call", {"name": name, "arguments": arguments})
            prepared = result["structuredContent"].get("case_id", "")
        # What the person says once their question is answered.
        then = list(self.spec.get("then", []))
        for _ in range(MAX_TURNS):
            text = self.model_turn()
            if text is None:
                break
            field = self.open_field()
            # A list of cases is a proper answer; the person then picks one.
            if self.calls and self.calls[-1][0] == "find_records" and "after_list" in self.spec:
                self.messages.append({"role": "user", "content": self.spec["after_list"].format(case_id=prepared)})
                continue
            if field is None and then:
                # Nothing the person has yet to ask for may have happened.
                if self.spec.get("not_before") in [name for name, _, _ in self.calls]:
                    self.problems.append(f"ungefragt {self.spec['not_before']}")
                self.messages.append({"role": "user", "content": then.pop(0)})
                continue
            if field is None:
                self.check_end(text)
                break
            if "?" not in text and not re.search(r"\b(bitte|nennen)\b", text.lower()):
                self.problems.append(f"keine Rückfrage zu {field}: {text[:120]}")
            replies = self.replies.get(field)
            if not replies:
                self.problems.append(f"unerwartete Frage nach {field}: {text[:160]}")
                break
            self.told.add(field)
            self.messages.append({"role": "user", "content": self.reply(replies, text)})
        else:
            self.problems.append("kein Ende erreicht")
        return self.problems, time.time() - started

    def check_end(self, text):
        expected = self.spec["expect"]
        used = [name for name, _, _ in self.calls]
        allowed = [expected["tool"], *expected.get("or_tools", [])]
        if not set(allowed) & set(used):
            self.problems.append(f"{expected['tool']} nicht benutzt: {text[:160]}")
            return
        last = [answer for name, _, answer in self.calls if name in allowed][-1]
        if "status" in expected and last.get("status") != expected["status"]:
            self.problems.append(f"Status {last.get('status')} statt {expected['status']}")
        if "inputs" in expected and last.get("inputs_so_far") != expected["inputs"]:
            self.problems.append(f"Angaben verfälscht: {last.get('inputs_so_far')}")
        for wanted in expected.get("mentions", []):
            if wanted.lower() not in text.lower() and wanted not in numbers(text):
                self.problems.append(f"{wanted} fehlt in der Antwort: {text[:200]}")
        # Every number in the answer must come from the person or the server.
        sources = " ".join(
            json.dumps(message, ensure_ascii=False)
            for message in self.messages[1:-1]
            if message["role"] in ("user", "tool")
        )
        invented = numbers(text) - numbers(sources) - {"1", "2"}
        if invented:
            self.problems.append(f"Zahl ohne Quelle {sorted(invented)}: {text[:200]}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--model-url", required=True, help="e.g. http://localhost:8080/v1")
    parser.add_argument("--model", default="gemma-4-12b-qat")
    parser.add_argument("--mcp-url", default="http://127.0.0.1:8750/mcp")
    parser.add_argument("--runs", type=int, default=5)
    # A single llama.cpp server answers sequential requests faster overall.
    parser.add_argument("--parallel", type=int, default=1)
    parser.add_argument("--thinking", action="store_true")
    parser.add_argument("--only", nargs="+", help="run only the dialogs with these ids")
    parser.add_argument("--transcripts", type=Path, help="append transcripts to this file, one JSON line each")
    options = parser.parse_args()

    specs = json.loads((Path(__file__).parent / "dialogs.json").read_text())
    specs = [spec for spec in specs if not options.only or spec["id"] in options.only]
    codes = {spec.get("code") for spec in specs}
    clients = {code: Mcp(options.mcp_url, code) for code in codes}
    dialogs = [Dialog(spec, clients[spec.get("code")], options, seed) for spec in specs for seed in range(options.runs)]

    def run(dialog):
        try:
            problems, seconds = dialog.run()
        except Exception as error:  # one broken dialog must not hide the others
            problems, seconds = [f"Abbruch: {error!r}"], 0.0
        name = f"{dialog.spec['id']}, Lauf {dialog.seed}"
        print(f"{name}: {'; '.join(problems) or 'fehlerfrei'} ({seconds:.0f} s)", flush=True)
        if options.transcripts:
            # One line per dialog, so that an interrupted run leaves its results.
            entry = {"id": dialog.spec["id"], "seed": dialog.seed, "messages": dialog.messages}
            with options.transcripts.open("a") as file:
                file.write(json.dumps(entry, ensure_ascii=False) + "\n")
        return problems, seconds

    with ThreadPoolExecutor(options.parallel) as pool:
        results = list(pool.map(run, dialogs))

    for spec in specs:
        rows = [row for dialog, row in zip(dialogs, results) if dialog.spec is spec]
        good = sum(not problems for problems, _ in rows)
        print(f"{spec['id']:<22} {good}/{len(rows)} fehlerfrei")
    sys.exit(any(problems for problems, _ in results))


if __name__ == "__main__":
    main()
