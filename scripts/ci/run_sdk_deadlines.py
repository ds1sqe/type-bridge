"""Run the four SDK deadline clients on fresh, independent direct and proxy routes."""

import json
import os
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[2]
CORE = ROOT / "type-bridge-core"
NODE = CORE / "crates/node"


def build_tests() -> dict[str, str]:
    # Compile once before starting the long-lived fixture or any clients.
    command = [
        "cargo",
        "test",
        "--locked",
        "--no-run",
        "--message-format=json-render-diagnostics",
        "-p",
        "type-bridge-server",
        "--test",
        "staged_integration_tests",
        "-p",
        "type-bridge",
        "--test",
        "deadline_policy_live",
        "-p",
        "type-bridge-c",
        "--test",
        "schema_package_abi",
    ]
    artifacts = subprocess.check_output(command, cwd=CORE, text=True)
    return {
        item["target"]["name"]: item["executable"]
        for line in artifacts.splitlines()
        if (item := json.loads(line))["reason"] == "compiler-artifact" and item["executable"]
    }


def run_client(command: list[str], env: dict[str, str]) -> None:
    subprocess.run(command, cwd=ROOT, env=env, check=True, timeout=360)


def run(directory: Path) -> None:
    tests = build_tests()
    env = {**os.environ, "TB_DEADLINE_FIXTURE_DIR": str(directory)}
    clients = [
        [
            sys.executable,
            "-m",
            "pytest",
            "-m",
            "proxy",
            "-q",
            "tests/integration/proxy/test_deadline_policy.py",
        ],
        [
            "npm",
            "--prefix",
            str(NODE),
            "run",
            "test:integration",
            "--",
            "tests/integration/deadline-policy.test.js",
        ],
        [
            tests["deadline_policy_live"],
            "--ignored",
            "--exact",
            "staged_deadline_none_and_typed_timeout_direct_and_proxy",
        ],
        [
            tests["schema_package_abi"],
            "--ignored",
            "--exact",
            "deadline_live::c_staged_deadline_none_and_typed_timeout_direct_and_proxy",
        ],
    ]
    server = [
        tests["staged_integration_tests"],
        "--ignored",
        "--exact",
        "deadline_live::sdk_deadline_fixture_serves_until_stopped",
        "--nocapture",
    ]
    with subprocess.Popen(server, cwd=CORE, env=env) as fixture:
        try:
            ready = directory / "fixture.json"
            deadline = time.monotonic() + 120
            while not ready.exists():
                if fixture.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError("deadline fixture did not start")
                time.sleep(0.1)
            entries = json.loads(ready.read_text())["entries"]
            routes = {
                f"{sdk}-{route}"
                for sdk in ("python", "node", "rust", "c")
                for route in ("direct", "proxy")
            }
            if (
                entries.keys() != routes
                or len({entry["database"] for entry in entries.values()}) != 8
            ):
                raise RuntimeError("expected eight independent deadline routes")
            with ThreadPoolExecutor(max_workers=len(clients)) as pool:
                results = [pool.submit(run_client, command, env) for command in clients]
                for result in results:
                    result.result()
        finally:
            (directory / "stop").touch()
            try:
                status = fixture.wait(timeout=120)
            except subprocess.TimeoutExpired:
                fixture.kill()
                raise
    if status:
        raise subprocess.CalledProcessError(status, server)
    # A missed test would leave the seeded stock, balance and purchase count unchanged.
    states = json.loads((directory / "states.json").read_text())
    if states != [[1, 1, 1, 1]] * 8:
        raise RuntimeError(f"expected one completed purchase per deadline route, got {states}")
    print("Verified one purchase after the timeout on each of eight SDK routes.")


if __name__ == "__main__":
    with TemporaryDirectory(prefix="typebridge-deadlines-") as temporary:
        run(Path(temporary))
