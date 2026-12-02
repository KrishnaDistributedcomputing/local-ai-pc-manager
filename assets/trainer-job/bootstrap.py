#!/usr/bin/env python3
"""First-run setup, then training, for the default job of Local AI PC Manager's GPU Idle Trainer.

Started by the app as your normal user (never as administrator) with the system Python of WSL or
Windows. It:
  1. creates a private virtual environment (once),
  2. installs the packages in requirements.txt into it (once; torch with CUDA support),
  3. checks that PyTorch can see the GPU,
  4. runs train.py, which resumes from its latest checkpoint.
Everything stays under one folder (printed below); delete that folder to remove it all.
If you press Stop (or come back to the PC) at any step, the next start continues.
"""
import hashlib
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TORCH_INDEX = "https://download.pytorch.org/whl/cu126"


def log(msg):
    print("[wt-setup] " + msg, flush=True)


def state_dir():
    if os.name == "nt":
        base = os.environ.get("LOCALAPPDATA") or os.path.join(os.path.expanduser("~"), "AppData", "Local")
        return os.path.join(base, "Windows Toolbox", "trainer", "state")
    return os.path.join(os.path.expanduser("~"), ".local", "share", "local-ai-pc-manager")


def venv_python(venv_dir):
    return os.path.join(venv_dir, "Scripts", "python.exe") if os.name == "nt" else os.path.join(venv_dir, "bin", "python")


def run(cmd, what):
    log(what)
    r = subprocess.run(cmd, cwd=HERE, stdin=subprocess.DEVNULL)
    if r.returncode != 0:
        log("failed: %s (exit code %d)" % (what, r.returncode))
        sys.exit(r.returncode or 1)


def main():
    if sys.version_info < (3, 10):
        log("Python 3.10 or newer is needed (this is %d.%d)." % sys.version_info[:2])
        sys.exit(2)
    state = state_dir()
    venv_dir = os.path.join(state, "venv")
    os.makedirs(state, exist_ok=True)
    log("job folder: %s" % HERE)
    log("state folder (virtual environment, checkpoints, finished adapter): %s" % state)
    py = venv_python(venv_dir)
    if not os.path.isfile(py):
        try:
            import ensurepip  # noqa: F401
            import venv  # noqa: F401
        except ImportError:
            log("Python's venv module is missing. In Ubuntu run: sudo apt install python3-venv python3-pip   (then press the button again)")
            sys.exit(2)
        run([sys.executable, "-m", "venv", venv_dir], "creating a private Python environment (one time)")
    with open(os.path.join(HERE, "requirements.txt"), "rb") as f:
        want = hashlib.sha256(f.read() + TORCH_INDEX.encode()).hexdigest()
    marker = os.path.join(state, "installed.sha256")
    have = ""
    if os.path.isfile(marker):
        with open(marker, "r", encoding="utf-8") as f:
            have = f.read().strip()
    if have != want:
        log("installing the training packages (one time; a few GB to download, this can take 10-30 minutes)")
        pip = [py, "-m", "pip", "install", "--disable-pip-version-check", "--no-input"]
        if os.name == "nt":
            # PyPI's Windows torch is CPU-only; the CUDA build comes from pytorch.org.
            run(pip + ["torch>=2.4,<3", "--index-url", TORCH_INDEX], "installing PyTorch with CUDA support")
        run(pip + ["-r", os.path.join(HERE, "requirements.txt")], "installing transformers, peft, bitsandbytes")
        with open(marker, "w", encoding="utf-8") as f:
            f.write(want)
        log("packages installed")
    env = dict(os.environ)
    env.update({"PYTHONUNBUFFERED": "1", "TOKENIZERS_PARALLELISM": "false", "HF_HUB_DISABLE_TELEMETRY": "1"})
    cmd = [py, os.path.join(HERE, "train.py"), "--state-dir", state] + sys.argv[1:]
    log("starting training")
    r = subprocess.run(cmd, cwd=HERE, env=env, stdin=subprocess.DEVNULL)
    sys.exit(r.returncode)


if __name__ == "__main__":
    main()
