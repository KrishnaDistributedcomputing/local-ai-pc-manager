Default job for the GPU Idle Trainer (Local AI PC Manager)
==========================================================
This folder is written by the "Set up and start (one click)" button. Do not edit bootstrap.py,
train.py or requirements.txt: the app checks them before every start and refuses to run changed
files (press the button again to restore them).

Your own files (never overwritten):
  my-data.jsonl     one JSON object per line: {"instruction": "...", "output": "..."} or {"text": "..."}
  my-settings.json  for example {"max_steps": 600, "model": "Qwen/Qwen2.5-0.5B-Instruct"}
                    keys: model, max_steps, batch_size, grad_accum, max_len, lr, lora_r, lora_alpha,
                    save_every, seed

The virtual environment, checkpoints and the finished adapter are NOT in this folder; the first
lines of the log show where they are (WSL: ~/.local/share/local-ai-pc-manager).
