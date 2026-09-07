"""Opt-in live tests. Credentials are read into memory and sent through stdin only."""
import argparse
import asyncio
import json
import sys
from datetime import datetime, timezone
from pathlib import Path

RUNTIME_COMMAND = [sys.executable, "-I", "-u", str(Path(__file__).with_name("runtime.py"))]

def load_config(path):
    values = {}
    for line in path.read_text().splitlines():
        if "=" in line and not line.lstrip().startswith("#"):
            key, value = line.split("=", 1)
            values[key.strip()] = value.strip().strip('"').strip("'")
    return {"model": values["MODEL"], "baseUrl": values["OPENAI_BASE_URL"].rstrip("/"),
            "apiKey": values["OPENAI_API_KEY"], "format": "chatCompletions",
            "contextLimit": 128000, "parameters": {"max_tokens": 512}}


async def invoke(config, messages, pause=False, cancel=False):
    process = await asyncio.create_subprocess_exec(
        *RUNTIME_COMMAND,
        stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE,
        stderr=asyncio.subprocess.DEVNULL)
    events = []
    try:
        process.stdin.write((json.dumps({**config, "messages": messages}) + "\n").encode())
        if pause:
            process.stdin.write(b'{"paused":true}\n')
        await process.stdin.drain()
        async with asyncio.timeout(90):
            while line := await process.stdout.readline():
                event = json.loads(line)
                events.append(event)
                if event["type"] == "error":
                    raise AssertionError(event["code"])
                if event == {"type": "state", "paused": True}:
                    assert not any(e["type"] in ("delta", "tool") for e in events)
                    if cancel:
                        process.stdin.close()
                        break
                    process.stdin.write(b'{"paused":false}\n')
                    await process.stdin.drain()
                if event["type"] == "done":
                    break
        await asyncio.wait_for(process.wait(), 3)
        assert process.returncode == 0
        if cancel:
            assert not any(e["type"] == "done" for e in events)
        else:
            assert events[-1]["type"] == "done"
        return events
    finally:
        if process.returncode is None:
            process.kill()
            await process.wait()


def text(events):
    return "".join(e["text"] for e in events if e["type"] == "delta")


async def main(config):
    marker = "DESKTOP-AGENT-7341"
    initial = {"role": "user", "content": f"请记住暗号 {marker}。只回复已记住。"}
    first = await invoke(config, [initial])
    assert text(first).strip()
    print("PASS basic_stream", flush=True)
    history = [initial, {"role": "assistant", "content": text(first)},
               {"role": "user", "content": "我刚才让你记住的暗号是什么？只回答暗号。"}]
    second = await invoke(config, history)
    assert marker in text(second)
    print("PASS multi_turn_history", flush=True)
    tool_events = await invoke(config, [{"role": "user", "content": "请调用 current_datetime 工具查询 UTC 当前日期时间，并简短回答。"}])
    calls = [e["call"] for e in tool_events if e["type"] == "tool"]
    assert calls and calls[0]["status"] == "running" and calls[-1]["status"] == "completed"
    result = json.loads(calls[-1]["output"])
    actual = datetime.fromisoformat(result["iso8601"])
    assert abs((datetime.now(timezone.utc) - actual).total_seconds()) < 90
    assert result["timezone"] == "UTC" and text(tool_events).strip()
    print("PASS tool_selection_result_and_stream", flush=True)
    changed = {**config, "parameters": {"max_tokens": 256, "temperature": 0.2, "top_p": 0.9}, "contextLimit": 16000}
    assert text(await invoke(changed, history)).find(marker) >= 0
    print("PASS changed_parameters_and_context_window", flush=True)
    resumed = await invoke(config, [{"role": "user", "content": "只回复测试成功。"}], pause=True)
    assert any(e == {"type": "state", "paused": True} for e in resumed)
    assert any(e == {"type": "state", "paused": False} for e in resumed)
    print("PASS pause_resume", flush=True)
    await invoke(config, [{"role": "user", "content": "不会发送到模型的取消测试"}], pause=True, cancel=True)
    print("PASS cancel_and_process_exit", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--allow-live", action="store_true", required=True)
    parser.add_argument("--env-file", type=Path, required=True)
    parser.add_argument("--wsl-distribution", help="From WSL, test the Windows wsl.exe bridge")
    args = parser.parse_args()
    if args.wsl_distribution:
        root = Path(__file__).resolve().parent
        RUNTIME_COMMAND = ["/mnt/c/Windows/System32/wsl.exe", "--distribution", args.wsl_distribution,
                           "--exec", str(root / ".venv/bin/python"), "-I", "-u",
                           str(root / "runtime.py"), "--wsl-bridge"]
    try:
        asyncio.run(main(load_config(args.env_file)))
    except Exception as error:
        # Do not print exception details, request payloads, or provider response bodies.
        print("FAIL " + type(error).__name__, flush=True)
        sys.exit(1)
