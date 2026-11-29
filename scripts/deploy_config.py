"""Build-tool adapter for the authoritative Go deployment renderer."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
MODES = ("diagnostic", "443")


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate JSON field")
        result[key] = value
    return result


def read_json(path):
    raw = Path(path).read_bytes()
    if len(raw) > 1024 * 1024:
        raise ValueError("configuration exceeds 1 MB")
    return json.loads(raw.decode("utf-8-sig"), object_pairs_hook=unique_object), raw


def render(config_path, output, mode=None, secret_path=None):
    output = Path(output).resolve()
    if output.exists():
        raise FileExistsError(output)
    executable = os.environ.get("NETGO_RENDERER")
    command = [executable] if executable else ["go", "run", "./cmd/netgoctl"]
    command += ["server", "render", "--config", str(Path(config_path).resolve()), "--output", str(output)]
    if mode:
        command += ["--mode", mode]
    if secret_path:
        command += ["--secrets", str(Path(secret_path).resolve())]
    result = subprocess.run(command, cwd=ROOT, capture_output=True, timeout=180)
    if result.returncode:
        raise ValueError("Go deployment renderer rejected configuration: " + result.stderr.decode("utf-8", errors="replace").strip())
    return read_json(output / "deployment.json")[0]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--config", required=True)
    parser.add_argument("--output", required=True)
    parser.add_argument("--mode", choices=MODES)
    parser.add_argument("--secrets")
    args = parser.parse_args()
    try:
        manifest = render(args.config, args.output, args.mode, args.secrets)
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        print("render failed: " + str(error), file=sys.stderr)
        return 2
    print(json.dumps({"output": str(Path(args.output).resolve()), "mode": manifest["local"]["mode"],
                      "auxiliary": manifest["auxiliary"] is not None, "secrets": "protected files; not printed"}))
    return 0
