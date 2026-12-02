#!/usr/bin/env python3
"""Default QLoRA job for Local AI PC Manager's GPU Idle Trainer.

Fine-tunes a small model (default Qwen2.5-0.5B-Instruct) with a LoRA adapter on a few examples.
Designed for a 4 GB laptop GPU: 4-bit base weights, batch size 1, gradient checkpointing.

* Resumable: a checkpoint (adapter + optimizer + step) is written every few steps and when the
  process is asked to stop. The next start continues from the latest one.
* Prints one machine-readable line per step, starting with "[wt-train]", which the app shows as
  progress, loss and time left.
* Runs as the normal user. It only talks to the network to download the base model from
  Hugging Face the first time (trust_remote_code is never enabled).

Your own data: put my-data.jsonl next to this file (one JSON object per line, either
{"instruction": "...", "output": "..."} or {"text": "..."}).
Your own settings: put my-settings.json next to this file, e.g. {"max_steps": 600}.
Edit those two files, not this one: the app checks this file has not been changed.
"""
import argparse
import json
import os
import random
import re
import shutil
import signal
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))

DEFAULTS = {
    "model": "Qwen/Qwen2.5-0.5B-Instruct",
    "max_steps": 200,
    "batch_size": 1,
    "grad_accum": 8,
    "max_len": 384,
    "lr": 2e-4,
    "lora_r": 8,
    "lora_alpha": 16,
    "save_every": 20,
    "seed": 42,
}
LIMITS = {
    "max_steps": (1, 100000),
    "batch_size": (1, 8),
    "grad_accum": (1, 128),
    "max_len": (64, 2048),
    "lr": (1e-6, 1e-2),
    "lora_r": (1, 64),
    "lora_alpha": (1, 256),
    "save_every": (1, 1000),
    "seed": (0, 2**31 - 1),
}
MODEL_RE = re.compile(r"^[A-Za-z0-9._-]{1,96}/[A-Za-z0-9._-]{1,96}$")
STOP = {"requested": False}


def log(msg):
    print(msg, flush=True)


def load_settings():
    s = dict(DEFAULTS)
    path = os.path.join(HERE, "my-settings.json")
    if os.path.isfile(path) and os.path.getsize(path) < 16384:
        try:
            with open(path, "r", encoding="utf-8") as f:
                user = json.load(f)
        except (OSError, ValueError) as e:
            log("[wt-train] ignoring my-settings.json (%s)" % e)
            user = {}
        if isinstance(user, dict):
            for k, v in user.items():
                if k == "model":
                    if isinstance(v, str) and MODEL_RE.match(v):
                        s[k] = v
                    else:
                        log("[wt-train] ignoring model %r: use the form owner/name" % (v,))
                elif k in LIMITS and isinstance(v, (int, float)) and not isinstance(v, bool):
                    lo, hi = LIMITS[k]
                    v = type(DEFAULTS[k])(v)
                    s[k] = min(max(v, lo), hi)
    return s


def load_examples(tok, max_len):
    path = os.path.join(HERE, "my-data.jsonl")
    source = "my-data.jsonl"
    if not (os.path.isfile(path) and os.path.getsize(path) > 0):
        path = os.path.join(HERE, "sample-data.jsonl")
        source = "sample-data.jsonl (built-in example)"
    rows = []
    with open(path, "r", encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            try:
                o = json.loads(line)
            except ValueError:
                continue
            if not isinstance(o, dict):
                continue
            if isinstance(o.get("text"), str) and o["text"].strip():
                ids = tok(o["text"], truncation=True, max_length=max_len)["input_ids"]
                rows.append((ids, list(ids)))
            elif isinstance(o.get("instruction"), str) and isinstance(o.get("output"), str):
                prompt = o["instruction"] + (("\n\n" + o["input"]) if isinstance(o.get("input"), str) and o["input"] else "")
                try:
                    ptxt = tok.apply_chat_template([{"role": "user", "content": prompt}], tokenize=False, add_generation_prompt=True)
                except Exception:
                    ptxt = "### Instruction:\n%s\n\n### Response:\n" % prompt
                p_ids = tok(ptxt, add_special_tokens=False)["input_ids"]
                a_ids = tok(o["output"] + (tok.eos_token or ""), add_special_tokens=False)["input_ids"]
                ids = (p_ids + a_ids)[:max_len]
                labels = ([-100] * len(p_ids) + a_ids)[:max_len]
                rows.append((ids, labels))
    if not rows:
        log("[wt-train] error: no usable training examples in %s" % source)
        sys.exit(4)
    log("[wt-train] data: %d examples from %s" % (len(rows), source))
    return rows


def latest_checkpoint(ckpt_dir):
    best = None
    if os.path.isdir(ckpt_dir):
        for name in os.listdir(ckpt_dir):
            m = re.fullmatch(r"step-(\d+)", name)
            if m and os.path.isfile(os.path.join(ckpt_dir, name, "state.json")):
                n = int(m.group(1))
                if best is None or n > best[0]:
                    best = (n, os.path.join(ckpt_dir, name))
    return best


def save_checkpoint(model, opt, step, ckpt_dir, losses):
    import torch
    final = os.path.join(ckpt_dir, "step-%d" % step)
    tmp = final + ".tmp"
    shutil.rmtree(tmp, ignore_errors=True)
    os.makedirs(tmp, exist_ok=True)
    model.save_pretrained(tmp)
    torch.save(opt.state_dict(), os.path.join(tmp, "optimizer.pt"))
    with open(os.path.join(tmp, "state.json"), "w", encoding="utf-8") as f:
        json.dump({"step": step, "losses": losses[-200:]}, f)
    shutil.rmtree(final, ignore_errors=True)
    os.replace(tmp, final)
    # keep the two newest checkpoints
    names = sorted((int(n[5:]) for n in os.listdir(ckpt_dir) if re.fullmatch(r"step-\d+", n)), reverse=True)
    for n in names[2:]:
        shutil.rmtree(os.path.join(ckpt_dir, "step-%d" % n), ignore_errors=True)
    log("[wt-train] checkpoint saved at step %d" % step)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--state-dir", required=True)
    ap.add_argument("--job-id", default="")
    args = ap.parse_args()
    cfg = load_settings()
    state = os.path.abspath(args.state_dir)
    ckpt_dir = os.path.join(state, "checkpoints")
    out_dir = os.path.join(state, "output", "adapter")
    os.makedirs(ckpt_dir, exist_ok=True)

    import torch

    if not torch.cuda.is_available():
        log("[wt-train] error: PyTorch cannot see a CUDA GPU. Update the NVIDIA driver on Windows and try again.")
        sys.exit(3)
    name = torch.cuda.get_device_name(0)
    total_gb = torch.cuda.get_device_properties(0).total_memory / 2**30
    log("[wt-train] gpu: %s, %.1f GB" % (name, total_gb))

    from transformers import AutoModelForCausalLM, AutoTokenizer

    torch.manual_seed(cfg["seed"])
    use_bf16 = torch.cuda.is_bf16_supported()
    dtype = torch.bfloat16 if use_bf16 else torch.float16
    tok = AutoTokenizer.from_pretrained(cfg["model"], trust_remote_code=False)
    if tok.pad_token_id is None:
        tok.pad_token = tok.eos_token
    examples = load_examples(tok, cfg["max_len"])

    def load_base(quantize):
        kw = {"trust_remote_code": False, "device_map": {"": 0}}
        if quantize:
            from transformers import BitsAndBytesConfig

            kw["quantization_config"] = BitsAndBytesConfig(
                load_in_4bit=True,
                bnb_4bit_quant_type="nf4",
                bnb_4bit_use_double_quant=True,
                bnb_4bit_compute_dtype=dtype,
            )
        try:
            return AutoModelForCausalLM.from_pretrained(cfg["model"], dtype=dtype, **kw)
        except TypeError:
            return AutoModelForCausalLM.from_pretrained(cfg["model"], torch_dtype=dtype, **kw)

    try:
        model = load_base(True)
        quant = True
        log("[wt-train] base model loaded in 4-bit (QLoRA)")
    except Exception as e:  # bitsandbytes missing or unsupported: a 0.5B model still fits in 16-bit
        log("[wt-train] 4-bit loading failed (%s); using 16-bit weights instead" % str(e)[:160])
        torch.cuda.empty_cache()
        model = load_base(False)
        quant = False

    from peft import LoraConfig, PeftModel, get_peft_model, prepare_model_for_kbit_training

    model.config.use_cache = False
    if quant:
        model = prepare_model_for_kbit_training(model, use_gradient_checkpointing=True)
    else:
        model.gradient_checkpointing_enable()
        model.enable_input_require_grads()

    resume = latest_checkpoint(ckpt_dir)
    start = 0
    losses = []
    if resume:
        start, path = resume
        model = PeftModel.from_pretrained(model, path, is_trainable=True)
        with open(os.path.join(path, "state.json"), "r", encoding="utf-8") as f:
            losses = json.load(f).get("losses", [])
        log("[wt-train] resuming from step %d" % start)
    else:
        lcfg = LoraConfig(
            r=cfg["lora_r"],
            lora_alpha=cfg["lora_alpha"],
            lora_dropout=0.05,
            target_modules=["q_proj", "k_proj", "v_proj", "o_proj", "gate_proj", "up_proj", "down_proj"],
            task_type="CAUSAL_LM",
        )
        model = get_peft_model(model, lcfg)
    for p in model.parameters():
        if p.requires_grad and p.dtype != torch.float32:
            p.data = p.data.float()
    trainable = [p for p in model.parameters() if p.requires_grad]
    opt = torch.optim.AdamW(trainable, lr=cfg["lr"], weight_decay=0.0)
    if resume and os.path.isfile(os.path.join(resume[1], "optimizer.pt")):
        try:
            opt.load_state_dict(torch.load(os.path.join(resume[1], "optimizer.pt"), map_location="cuda", weights_only=True))
        except Exception as e:
            log("[wt-train] optimizer state not restored (%s)" % str(e)[:120])
    scaler = None if use_bf16 else torch.amp.GradScaler("cuda")

    total = cfg["max_steps"]
    if start >= total:
        log("[wt-train] already trained %d steps (the limit is %d). Raise max_steps in my-settings.json to continue." % (start, total))
    order = list(range(len(examples)))
    random.Random(cfg["seed"]).shuffle(order)

    def stop_handler(signum, frame):
        STOP["requested"] = True

    for sig in (signal.SIGINT, signal.SIGTERM, getattr(signal, "SIGHUP", signal.SIGTERM)):
        try:
            signal.signal(sig, stop_handler)
        except (ValueError, OSError):
            pass

    def batch(step, micro):
        base = (step * cfg["grad_accum"] + micro) * cfg["batch_size"]
        rows = [examples[order[(base + i) % len(order)]] for i in range(cfg["batch_size"])]
        width = max(len(r[0]) for r in rows)
        ids = torch.full((len(rows), width), tok.pad_token_id, dtype=torch.long)
        lab = torch.full((len(rows), width), -100, dtype=torch.long)
        att = torch.zeros((len(rows), width), dtype=torch.long)
        for i, (a, b) in enumerate(rows):
            ids[i, : len(a)] = torch.tensor(a)
            lab[i, : len(b)] = torch.tensor(b)
            att[i, : len(a)] = 1
        return ids.cuda(), lab.cuda(), att.cuda()

    model.train()
    last_save = time.time()
    t_run = time.time()
    step = start
    while step < total and not STOP["requested"]:
        t0 = time.time()
        opt.zero_grad(set_to_none=True)
        acc = 0.0
        for micro in range(cfg["grad_accum"]):
            ids, lab, att = batch(step, micro)
            with torch.autocast("cuda", dtype=dtype):
                out = model(input_ids=ids, attention_mask=att, labels=lab)
            loss = out.loss / cfg["grad_accum"]
            if scaler:
                scaler.scale(loss).backward()
            else:
                loss.backward()
            acc += loss.item()
        if scaler:
            scaler.unscale_(opt)
        torch.nn.utils.clip_grad_norm_(trainable, 1.0)
        if scaler:
            scaler.step(opt)
            scaler.update()
        else:
            opt.step()
        step += 1
        losses.append(round(acc, 4))
        sec = time.time() - t0
        mem = torch.cuda.max_memory_allocated() / 2**30
        log("[wt-train] step=%d total=%d loss=%.4f sec_per_step=%.2f vram_gb=%.2f" % (step, total, acc, sec, mem))
        if step % cfg["save_every"] == 0 or time.time() - last_save > 300:
            save_checkpoint(model, opt, step, ckpt_dir, losses)
            last_save = time.time()
    if STOP["requested"]:
        save_checkpoint(model, opt, step, ckpt_dir, losses)
        log("[wt-train] stopped at step %d; it will resume from here" % step)
        sys.exit(0)
    if step > start:
        save_checkpoint(model, opt, step, ckpt_dir, losses)
    shutil.rmtree(out_dir, ignore_errors=True)
    os.makedirs(out_dir, exist_ok=True)
    model.save_pretrained(out_dir)
    tok.save_pretrained(out_dir)
    final = losses[-1] if losses else 0.0
    first = losses[0] if losses else 0.0
    with open(os.path.join(state, "output", "result.json"), "w", encoding="utf-8") as f:
        json.dump({"steps": step, "first_loss": first, "final_loss": final, "seconds": round(time.time() - t_run, 1), "model": cfg["model"]}, f)
    log("[wt-train] done steps=%d first_loss=%.4f final_loss=%.4f" % (step, first, final))
    log("[wt-train] adapter saved to %s" % out_dir)


if __name__ == "__main__":
    main()
