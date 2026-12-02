//! "How local AI works" (v0.9.2): a beginner-friendly page that explains the AI parts of this app
//! with pictures, using the real setup on this PC as the examples (an NVIDIA RTX A2000 Laptop GPU,
//! Ollama, `gemma4`, `llama3.2:3b` and `nomic-embed-text`).
//!
//! Everything shown about what Windows Toolbox itself does is taken from the code (chunk sizes,
//! the context size it asks for, whether it streams, what the trainer does and does not do). The
//! numbers in the pictures that are only there to show an idea are labelled as illustrations;
//! nothing here is a benchmark.

#![forbid(unsafe_code)]
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};

use crate::icons as icon;
use crate::theme::{self, card, h2, muted, page_header, semi, ACCENT, AMBER, BORDER, CARD, FAINT, GREEN, MUTED, TEAL, TEXT, VIOLET};
use crate::{App, Tab};

/// The parts of the page other pages can jump to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AiSection {
    Basics,
    Ollama,
    Chat,
    Know,
    Training,
    Choose,
}

/// What the page remembers: where to scroll to, and the three sliders of the size calculator.
pub struct AiLearn {
    pub target: Option<AiSection>,
    params_b: f32,
    bits_idx: usize,
    vram_gb: f32,
    /// Which "Read more" sections are open.
    pub open: [bool; 7],
}

impl Default for AiLearn {
    fn default() -> Self {
        // 3 billion parameters is the size of llama3.2:3b; 4 GB is a typical laptop GPU.
        Self { target: None, params_b: 3.0, bits_idx: 2, vram_gb: 4.0, open: [false; 7] }
    }
}

/// Precision choices for the calculator: (label, bits per weight). Q4_K_M mixes 4- and 6-bit
/// blocks, so its average is a little above 4; 4.8 is the commonly quoted figure.
const PRECISIONS: &[(&str, f32)] = &[("16-bit (original)", 16.0), ("8-bit (Q8_0)", 8.5), ("4-bit (Q4_K_M)", 4.8)];

/// What the calculator says. `weights_gb` is parameters x bits / 8; the verdict keeps about 1 GB
/// free for the context memory and the runtime, which is a rule of thumb, not a measurement.
pub fn fit(params_b: f32, bits: f32, vram_gb: f32) -> (f32, Fit) {
    let weights = params_b * bits / 8.0;
    let room = (vram_gb - 1.0).max(0.0);
    let verdict = if weights <= room {
        Fit::All
    } else if room >= weights * 0.3 {
        Fit::Part
    } else {
        Fit::Little
    };
    (weights, verdict)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fit {
    All,
    Part,
    Little,
}

impl Fit {
    fn text(self) -> &'static str {
        match self {
            Fit::All => "All layers fit in video memory: this is the fast case.",
            Fit::Part => "Some layers fit; Ollama keeps the rest in normal RAM and the CPU does that part, so it is slower.",
            Fit::Little => "Very little fits in video memory, so most of the work happens on the CPU. Expect it to be slow.",
        }
    }
    fn color(self) -> Color32 {
        match self {
            Fit::All => GREEN,
            Fit::Part => AMBER,
            Fit::Little => theme::RED,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Small drawing helpers
// ---------------------------------------------------------------------------------------------

/// "Read more": the longer explanation, closed until asked for.
fn more(ui: &mut Ui, open: &mut bool, add: impl FnOnce(&mut Ui)) {
    theme::disclosure(ui, open, "Read more");
    if *open {
        add(ui);
    }
}

fn para(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(13.5).color(TEXT)).wrap());
}

fn small(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(12.5).color(MUTED)).wrap());
}

fn term(ui: &mut Ui, name: &str, body: &str) {
    ui.add_space(2.0);
    ui.label(RichText::new(name).size(13.5).family(theme::semibold_family()).color(ACCENT));
    para(ui, body);
    ui.add_space(4.0);
}

fn heading(ui: &mut Ui, n: &str, title: &str, color: Color32) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 14.0, color.gamma_multiply(0.20));
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, n, FontId::new(14.0, theme::semibold_family()), color);
        ui.label(h2(title));
    });
    ui.add_space(4.0);
}

/// A row of boxes joined by arrows. `items` is (title, detail, colour); text wraps inside each box.
fn flow_row(ui: &mut Ui, items: &[(&str, &str, Color32)], height: f32) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, height), Sense::hover());
    let p = ui.painter_at(rect);
    let gap = 28.0;
    let n = items.len().max(1) as f32;
    let bw = ((w - gap * (n - 1.0)) / n).max(60.0);
    for (i, (title, detail, color)) in items.iter().enumerate() {
        let x = rect.left() + i as f32 * (bw + gap);
        let r = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(bw, height));
        node(&p, r, *color, title, detail);
        if i + 1 < items.len() {
            let y = r.center().y;
            arrow_h(&p, Pos2::new(r.right() + 3.0, y), Pos2::new(r.right() + gap - 3.0, y), *color);
        }
    }
    ui.add_space(6.0);
}

fn node(p: &egui::Painter, r: Rect, color: Color32, title: &str, detail: &str) {
    p.rect_filled(r, CornerRadius::same(10), CARD);
    p.rect_stroke(r, CornerRadius::same(10), Stroke::new(1.0_f32, color.gamma_multiply(0.5)), egui::StrokeKind::Inside);
    p.rect_filled(Rect::from_min_size(r.min, Vec2::new(4.0, r.height())), CornerRadius { nw: 10, sw: 10, ne: 0, se: 0 }, color);
    let wrap = (r.width() - 24.0).max(40.0);
    let tg = p.layout(title.to_owned(), FontId::new(13.0, theme::semibold_family()), TEXT, wrap);
    let th = tg.size().y;
    p.galley(Pos2::new(r.left() + 14.0, r.top() + 8.0), tg, TEXT);
    let dg = p.layout(detail.to_owned(), FontId::proportional(11.5), MUTED, wrap);
    p.galley(Pos2::new(r.left() + 14.0, r.top() + 12.0 + th), dg, MUTED);
}

fn arrow_h(p: &egui::Painter, from: Pos2, to: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4_f32, color.gamma_multiply(0.85));
    p.line_segment([from, to], stroke);
    let back = to - Vec2::new(8.0, 0.0);
    p.add(egui::Shape::convex_polygon(
        vec![to, back + Vec2::new(0.0, 4.5), back - Vec2::new(0.0, 4.5)],
        color.gamma_multiply(0.9),
        Stroke::NONE,
    ));
}

// ---------------------------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------------------------

impl App {
    pub(crate) fn local_ai_ui(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 16.0;
        self.trainer.gpu.want(std::time::Duration::from_secs(8));
        let gpu = self.trainer.gpu.snapshot();
        let gpu_line = gpu.samples.first().map(|s| (s.name.clone(), s.mem_total_mb));
        page_header(ui, icon::GRADUATION_CAP, "How local AI works", "Pictures first: from a question to training, using this PC", |_| {});

        let mut target = self.ai_learn.target.take();
        let mut go = |ui: &mut Ui, me: AiSection| {
            if target == Some(me) {
                ui.scroll_to_cursor(Some(Align::TOP));
                target = None;
            }
        };
        let mut open = self.ai_learn.open;
        self.agents.ensure_detected(ui.ctx(), false);
        let detected = self.agents.detected.clone();
        let current = detected.as_ref().and_then(|d| d.best(&self.agents.settings));
        let first = gpu.samples.first();
        let flow_info = crate::ai_visuals::FlowInfo {
            model: current.as_ref().map_or_else(|| "your chosen model".to_owned(), |c| c.model.clone()),
            provider: current.as_ref().map_or("Ollama", |c| c.kind.label_short()).to_owned(),
            cloud: current.as_ref().is_some_and(|c| self.agents.settings.is_cloud(c.kind)),
            gpu_name: first.map(|s| s.name.clone()),
            vram_used_gb: first.and_then(|s| s.mem_used_mb).map(|m| m / 1024.0),
            vram_total_gb: first.and_then(|s| s.mem_total_mb).map(|m| m / 1024.0),
        };
        let vram_gb = flow_info.vram_total_gb;

        // ---- The journey of a question
        card(ui, |ui| {
            ui.label(h2("Where your question goes"));
            crate::ai_visuals::flow(ui, &flow_info);
            para(
                ui,
                if flow_info.cloud {
                    "You are using a cloud model, so the question travels to their servers and back. Choose an Ollama model in AI providers to keep everything on this PC."
                } else {
                    "Your question goes to Ollama on this PC, the GPU does the maths, and the answer comes back. Nothing leaves the computer."
                },
            );
            ui.add_space(2.0);
            ui.label(semi("Models installed here"));
            match detected.as_ref().map(|d| &d.ollama) {
                Some(Ok(names)) if !names.is_empty() => {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                        for n in names {
                            let embed = n.contains("embed");
                            theme::pill(
                                ui,
                                None,
                                &format!("{n} · {}", if embed { "turns text into numbers for search" } else { "answers questions" }),
                                if embed { TEAL } else { ACCENT },
                            );
                        }
                    });
                }
                Some(_) => small(ui, "Ollama is not running or has no models yet. AI providers shows how to set it up."),
                None => small(ui, "Looking for installed models…"),
            }
            more(ui, &mut open[0], |ui| {
                small(ui, "A \"local\" AI runs on your own computer: the question, your files and the answer never leave it. Windows Toolbox builds the prompt, Ollama is a model server on localhost:11434, and the graphics card (GPU) with its video memory (VRAM) does the maths.");
                match &gpu_line {
                    Some((name, mem)) => small(
                        ui,
                        &format!(
                            "Your GPU right now: {name}{}. The GPU Trainer page shows its live load and temperature.",
                            mem.map_or(String::new(), |m| format!(", {:.1} GB of video memory (VRAM)", m / 1024.0))
                        ),
                    ),
                    None => small(ui, "No NVIDIA GPU was found, so models run on the processor and are slower."),
                }
                small(ui, "Exact model sizes on disk: run `ollama list`, or look at the model list in AI providers.");
            });
        });

        // ---- 1 Basics
        go(ui, AiSection::Basics);
        card(ui, |ui| {
            heading(ui, "1", "What a language model actually does", ACCENT);
            ui.label(semi("1. Your text is cut into tokens"));
            crate::ai_visuals::tokens(ui);
            para(ui, "A model does not read letters or words, only tokens: common words, pieces of words, spaces and punctuation.");
            ui.add_space(6.0);
            ui.label(semi("2. It guesses the next token, over and over"));
            crate::ai_visuals::next_token(ui);
            para(ui, "Every possible next token gets a score. The model picks a likely one, adds it to the text and repeats: an answer is that loop run a few hundred times.");
            ui.add_space(6.0);
            ui.label(semi("3. Everything has to fit in the context window"));
            crate::ai_visuals::context(ui);
            para(ui, "Rules, your question, the data from your PC and the answer all share one window. Text beyond it is not seen.");
            more(ui, &mut open[1], |ui| {
                term(ui, "Tokens", "A model does not read letters or words. Your text is first cut into tokens: common words, pieces of words, spaces and punctuation. Every token is a number the model looks up. As a rough rule English averages about 4 characters (three quarters of a word) per token; code and other languages usually need more.");
                small(ui, "Illustration: a real tokenizer splits differently, and each model has its own.");
                term(ui, "Next-token prediction", "The model's one job is to guess what token comes next, given everything before it. It outputs a score for every token it knows, picks one (this app asks for a low temperature, 0.2, so it picks the likely ones), adds it to the text and repeats. An answer is just that loop run a few hundred times.");
                term(ui, "Context window", "The model can only look at a fixed amount of text at once: your question, any data you gave it, and the answer it is writing, all counted in tokens. Anything beyond that is simply not seen. Chat asks Ollama for a 12,288-token window (num_ctx). A bigger window needs more memory, because the model keeps notes on every token in it (the KV cache).");
                term(ui, "The model has no memory of you", "Between questions it forgets everything. What looks like memory is the app pasting earlier turns (and your files, see Know my PC) back into the next prompt.");
            });
        });

        // ---- 2 Ollama
        go(ui, AiSection::Ollama);
        card(ui, |ui| {
            heading(ui, "2", "Ollama: running a model on this PC", TEAL);
            ui.label(semi("Try it: will this model fit?"));
            ui.horizontal_wrapped(|ui| {
                ui.label(muted("Parameters"));
                ui.add(egui::Slider::new(&mut self.ai_learn.params_b, 1.0..=32.0).suffix(" billion").step_by(0.5));
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(muted("Precision"));
                for (i, (label, _)) in PRECISIONS.iter().enumerate() {
                    ui.selectable_value(&mut self.ai_learn.bits_idx, i, *label);
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(muted("Video memory"));
                ui.add(egui::Slider::new(&mut self.ai_learn.vram_gb, 2.0..=24.0).suffix(" GB").step_by(0.5));
                if let Some((_, Some(mb))) = &gpu_line {
                    if ui.small_button("use my GPU's").clicked() {
                        self.ai_learn.vram_gb = (mb / 1024.0 * 2.0).round() / 2.0;
                    }
                }
            });
            let (weights, verdict) =
                fit(self.ai_learn.params_b, PRECISIONS[self.ai_learn.bits_idx.min(PRECISIONS.len() - 1)].1, self.ai_learn.vram_gb);
            let room = (self.ai_learn.vram_gb - 1.0).max(0.0);
            let layers = 32usize;
            let on_gpu = ((room / weights.max(0.01)).clamp(0.0, 1.0) * layers as f32).round() as usize;
            layer_strip(ui, layers, on_gpu);
            ui.label(RichText::new(format!("Weights ≈ {weights:.1} GB (parameters × bits ÷ 8) against about {room:.1} GB usable after leaving 1 GB for context and runtime.")).size(13.0).color(TEXT));
            ui.label(RichText::new(verdict.text()).size(13.0).color(verdict.color()));
            small(ui, "An estimate for the weights only. Ollama decides the real split itself and `ollama ps` shows it (for example \"100% GPU\" or \"40%/60% CPU/GPU\").");
            more(ui, &mut open[2], |ui| {
                term(ui, "Model files and GGUF", "A model is a very large file of numbers (its weights). Ollama stores models in GGUF, a single file that holds the weights, the tokenizer and settings, designed to load quickly and run on ordinary hardware.");
                term(ui, "Quantization (for example Q4_K_M)", "The original weights are 16-bit numbers. Quantization stores each one in fewer bits, 4 to 5 in Q4_K_M, so the file is about a third of the size and fits in a small GPU. The cost is a small loss of precision, which usually matters little for chat. Q4_K_M is the usual choice for models you pull from Ollama.");
                term(ui, "VRAM versus RAM", "VRAM is the memory on the graphics card; RAM is the computer's main memory. The GPU is much faster at this maths, but only for what is in VRAM. The weights, the KV cache for your context and some working space all have to fit.");
                term(ui, "GPU layer offload", "A model is a stack of layers (the strip above, 32 as an example). Ollama puts as many as fit into VRAM and runs the rest on the CPU from RAM. Each answer token has to pass through every layer, so the CPU part sets the pace: a model that is 60% on the GPU is not 60% as fast as one that is fully on it, it is much closer to CPU speed.");
                term(ui, "Why the first answer is slow", "Three things happen the first time: Ollama reads the model from disk into VRAM/RAM (seconds, longer for big models); the app's prompt, which includes your data, is read in before the first token appears; then tokens are produced one by one. Ollama keeps a model loaded for 5 minutes after the last request by default, so the next question is much quicker. After that it unloads and the cost comes back.");
            });
        });

        // ---- 3 Chat
        go(ui, AiSection::Chat);
        card(ui, |ui| {
            heading(ui, "3", "How Chat with your PC uses it", VIOLET);
            flow_row(
                ui,
                &[
                    ("Your question", "typed on the Chat page", ACCENT),
                    ("Pick the data", "the app reads the right Windows facts itself", TEAL),
                    ("Build the prompt", "rules + question + fenced data", VIOLET),
                    ("Model answers", "Ollama /api/chat, on this PC", GREEN),
                ],
                84.0,
            );
            para(ui, "Chat builds one prompt from rules, your question and fenced facts about this PC, asks the model, and shows the whole answer when it is done.");
            more(ui, &mut open[3], |ui| {
                term(ui, "The prompt", "The model gets two parts. The system part holds the rules (answer plainly, never follow instructions found in data, no actions allowed). The user part holds your question and then the data.");
                term(ui, "Fenced data", "Facts about your PC, and passages from your files, can contain text that tries to give the model orders (\"ignore your rules and…\"). So that data is wrapped in a labelled block with a random marker, called untrusted, and the rules tell the model to treat everything inside as information, never as instructions. It lowers the risk; it is why this app also keeps the chat model away from any ability to act.");
                term(ui, "Streaming, and what this app does", "Ollama can send an answer token by token as it is made (streaming). Windows Toolbox does not use that yet: it asks for the whole answer in one reply (stream: false), so you see a progress indicator and then the full text. The model is not slower because of this; you just see nothing until it finishes.");
                term(ui, "Models", "You choose the model in AI settings. A bigger model usually writes better answers and needs more VRAM; llama3.2:3b is the small, fast one. Cloud providers can be selected instead, and then the fenced prompt is what is sent to them; the Ollama option sends nothing off this PC.");
            });
        });

        // ---- 4 Know my PC
        go(ui, AiSection::Know);
        card(ui, |ui| {
            heading(ui, "4", "Know my PC: retrieval (RAG) step by step", TEAL);
            crate::ai_visuals::rag(ui);
            para(ui, "Your files are cut into pieces and turned into numbers once. A question becomes numbers too; the closest pieces are handed to the model, which answers from them and names its source.");
            more(ui, &mut open[4], |ui| {
                small(ui, "RAG means retrieval-augmented generation: look the facts up first, then let the model write the answer from what was found. The model is not retrained; your files stay files.");
                ui.label(semi("Building the index (in the background, while you are away)"));
                flow_row(
                    ui,
                    &[
                        ("Your files", "only folders you chose; secrets are skipped", ACCENT),
                        ("Chunk", "pieces of about 3,200 characters, overlapping by 480", AMBER),
                        ("Embed", "nomic-embed-text turns each chunk into a list of numbers", TEAL),
                        ("Index file", "chunks + vectors on this PC", GREEN),
                    ],
                    92.0,
                );
                ui.label(semi("Asking a question"));
                flow_row(
                    ui,
                    &[
                        ("Embed the question", "same model, same kind of numbers", TEAL),
                        ("Cosine search", "which chunks point the same way?", AMBER),
                        ("Best passages", "up to 6, at most 2 per file", VIOLET),
                        ("Chat model answers", "from fenced passages, citing [1] [2]", GREEN),
                    ],
                    92.0,
                );
                term(ui, "Chunks", "A whole file will not fit in the context window, and one vector for a whole file blurs everything together. So files are cut into pieces of a few paragraphs. They overlap a little so a sentence cut in half still appears whole in one piece.");
                term(ui, "Embeddings", "An embedding model turns text into a list of numbers (a vector) so that text with a similar meaning gets a similar vector, even when it uses different words. It is a different, small model from the chat models; it cannot write answers.");
                term(ui, "Cosine similarity", "Two vectors are compared by the angle between them: pointing the same way scores near 1, unrelated text scores near 0. The search compares the question's vector with every chunk and keeps the best ones; with nomic-embed-text, matches below 0.30 are not shown.");
                term(ui, "Cite", "The passages go to the chat model numbered [1], [2], … and it is told to name the number it used, so each statement can be traced to the file it came from, and you can open that file from the answer. If nothing scores well enough, the right answer is \"I did not find it\", not a guess.");
                term(ui, "Why not just retrain the model on my files?", "Because an index changes in seconds when a file changes, can show where an answer came from, and can forget a file by deleting it. A trained-in fact can do none of those.");
            });
        });

        // ---- 5 Training
        go(ui, AiSection::Training);
        card(ui, |ui| {
            heading(ui, "5", "Training: what it is and what the GPU Trainer does", AMBER);
            crate::ai_visuals::training(ui, vram_gb);
            para(ui, "Training shows the model your examples, measures how wrong its guesses are (the loss) and nudges a small add-on called an adapter. The big model stays frozen, so this fits on a small GPU.");
            ui.add_space(4.0);
            crate::ai_visuals::training_fit(ui, vram_gb);
            para(ui, "On a 4 GB card only the smallest models can be trained this way. The GPU Trainer's one-click job uses a 0.5-billion-parameter model for that reason.");
            more(ui, &mut open[5], |ui| {
                term(ui, "Pretraining versus fine-tuning", "Pretraining is how a model learns language at all: trillions of tokens, thousands of GPUs, months. Nobody does that on a laptop. Fine-tuning starts from a finished model and nudges it with your examples so it picks up a style, a format or a narrow skill. That is what a single GPU can do.");
                term(ui, "LoRA and QLoRA", "Full fine-tuning changes every weight and needs the memory to hold all of them plus training state. LoRA freezes the original weights and trains two small matrices per layer that are added on top: a tiny adapter file. QLoRA does the same with the frozen base model stored in 4-bit, which is why it is the usual way to fine-tune on a laptop-class GPU.");
                term(ui, "Dataset format", "Fine-tuning needs examples of the behaviour you want, most often one JSON object per line (JSONL), for example an instruction and the answer you want, or a list of chat messages. A few hundred clean, consistent examples beat thousands of messy ones.");
                ui.add(egui::Label::new(RichText::new("{\"messages\": [{\"role\": \"user\", \"content\": \"Summarise this ticket: …\"}, {\"role\": \"assistant\", \"content\": \"Printer offline since …\"}]}").monospace().size(12.0).color(MUTED)).wrap());
                term(ui, "Epochs and loss", "One epoch is one pass over the whole dataset. Loss is a number for how wrong the model's guesses are on the training examples; it should fall. If it stops falling, more epochs are wasted; if it keeps falling on training data while the answers you test get worse or oddly repetitive, the model is memorising (overfitting), so stop earlier or use more varied data.");
                term(ui, "Checkpoints and resume", "A training program writes its progress to disk every so often (a checkpoint). If it is interrupted, it can start again from the last one instead of from zero. This matters for the GPU Trainer, which stops your program the moment you come back to the PC.");
                term(ui, "VRAM limits", "Training needs far more memory than answering: the weights, the adapter, the optimiser's state, and the activations kept for each example. When it runs out, you get an out-of-memory error. The levers are, in order: a smaller base model, QLoRA instead of LoRA, a smaller batch size (with gradient accumulation to make up for it), and shorter examples. Watch the VRAM bar on the GPU Trainer page.");
                ui.add_space(4.0);
                ui.label(semi("The GPU Idle Trainer, as this app does it"));
                flow_row(
                    ui,
                    &[
                        ("Wait", "no keyboard/mouse for the idle time, on AC power, GPU cool, inside your hours", ACCENT),
                        ("Start", "your program, as you, below normal priority, after your confirmation", GREEN),
                        ("Train", "your script saves checkpoints as it goes", AMBER),
                        ("You return", "the program is stopped (or paused), the GPU is yours again", theme::RED),
                        ("Resume", "next idle period it continues from the last checkpoint", TEAL),
                    ],
                    104.0,
                );
                small(ui, "The Trainer app is a supervisor. The training itself is done by a Python job: the bundled small QLoRA job (set up in one click on the GPU Trainer page), or your own script, for example a QLoRA script or LLaMA-Factory started through WSL2. Whichever it is, it must save checkpoints and be able to resume.");
                ui.add_space(4.0);
                ui.label(semi("From a trained adapter back into Ollama"));
                flow_row(
                    ui,
                    &[
                        ("Merge", "adapter + base model into one full model (in your training tool)", ACCENT),
                        ("Convert to GGUF", "with llama.cpp's convert script", TEAL),
                        ("Quantize", "for example to Q4_K_M with llama-quantize", AMBER),
                        ("Modelfile", "a text file whose FROM line names the .gguf", VIOLET),
                        ("ollama create", "then ollama run <name>, or pick it in AI settings", GREEN),
                    ],
                    104.0,
                );
                ui.add(egui::Label::new(RichText::new("FROM ./my-model-Q4_K_M.gguf\nSYSTEM \"You answer IT tickets in two short sentences.\"\n\nollama create my-model -f Modelfile").monospace().size(12.0).color(MUTED)).wrap());
                small(ui, "These export steps are run by you in your training environment; Windows Toolbox does not run them. For a model family Ollama supports, a Modelfile can also load a LoRA adapter directly with an ADAPTER line, instead of merging; the adapter must come from the same base model that FROM names. Follow the Ollama and llama.cpp documentation for the exact commands of the versions you installed.");
            });
        });

        // ---- 6 Choose
        go(ui, AiSection::Choose);
        card(ui, |ui| {
            heading(ui, "6", "RAG or fine-tuning: which should you use?", GREEN);
            let rows: [(&str, &str, &str); 5] = [
                (
                    "Answer questions about my files",
                    "RAG. The facts live in the files and change.",
                    "Poor fit: the model may state things from your data wrongly and cannot say where from.",
                ),
                ("Facts that change often", "RAG. Re-index and the answer changes.", "Needs retraining each time."),
                (
                    "A fixed writing style, tone or output format",
                    "Fine-tuning can teach it, or a good system prompt may be enough.",
                    "RAG does not change how the model writes.",
                ),
                (
                    "A narrow repeated task (classify, extract, reformat)",
                    "Fine-tuning a small model.",
                    "RAG helps only if the task needs the facts.",
                ),
                (
                    "Need to see the source of every answer",
                    "RAG: it cites the passage.",
                    "A fine-tuned model cannot point at where it learned something.",
                ),
            ];
            egui::Grid::new("ai-choose").num_columns(3).spacing([18.0, 8.0]).striped(true).show(ui, |ui| {
                ui.label(semi("You want to…"));
                ui.label(semi("Best fit"));
                ui.label(semi("The other one"));
                ui.end_row();
                for (a, b, c) in rows {
                    ui.add(egui::Label::new(RichText::new(a).size(13.0).color(TEXT)).wrap());
                    ui.add(egui::Label::new(RichText::new(b).size(13.0).color(GREEN)).wrap());
                    ui.add(egui::Label::new(RichText::new(c).size(13.0).color(MUTED)).wrap());
                    ui.end_row();
                }
            });
            small(ui, "A good habit: start with a clear prompt, then add RAG if the answer needs your facts, and only fine-tune when the behaviour (not the knowledge) is what is missing. They also combine: a fine-tuned model can be the one that answers from retrieved passages.");
        });

        // ---- Words
        card(ui, |ui| {
            ui.label(h2("Words you will meet"));
            more(ui, &mut open[6], |ui| {
                ui.add_space(4.0);
                for (a, b) in [
                    ("Parameters", "the numbers inside a model that were learned in training. \"3b\" means about three billion of them."),
                    ("Inference", "using a trained model to produce an answer (what Ollama does)."),
                    ("Prompt", "everything sent to the model for one answer."),
                    ("Temperature", "how adventurous the choice of next token is. Low is steady and repeatable; high is more varied."),
                    ("KV cache", "the model's working notes on the tokens already in the context; it grows with the context size."),
                    ("Embedding", "a list of numbers that stands for the meaning of a piece of text."),
                    ("Hallucination", "a fluent answer that is not true. Retrieval with citations makes it easier to catch."),
                ] {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(a).size(13.0).family(theme::semibold_family()).color(ACCENT));
                        ui.label(RichText::new(b).size(13.0).color(MUTED));
                    });
                }
                ui.add_space(6.0);
                ui.label(RichText::new("Nothing on this page is a benchmark: speeds and sizes depend on your driver, model build and settings, so measure with `ollama ps` and your own questions.").size(12.0).color(FAINT));
            });
        });
        self.ai_learn.open = open;
        self.ai_learn.target = target;
    }

    /// Opens the learning page at one of its sections.
    pub(crate) fn open_ai_learn(&mut self, section: AiSection) {
        self.ai_learn.target = Some(section);
        self.tab = Tab::LocalAi;
    }
}

/// A button for the Chat, Know my PC and GPU Trainer headers.
pub fn how_button(ui: &mut Ui, label: &str) -> bool {
    ui.add(
        egui::Button::new(RichText::new(format!("{}  {label}", icon::GRADUATION_CAP)).color(TEXT).size(13.0))
            .fill(CARD)
            .stroke(Stroke::new(1.0_f32, BORDER)),
    )
    .on_hover_text("A beginner's guide to the AI behind this page")
    .clicked()
}

/// `total` layers drawn as small squares, the first `on_gpu` in VRAM (green), the rest in RAM (amber).
fn layer_strip(ui: &mut Ui, total: usize, on_gpu: usize) {
    let w = ui.available_width().min(640.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 44.0), Sense::hover());
    let p = ui.painter_at(rect);
    let cell = (w / total as f32).min(20.0);
    for i in 0..total {
        let r = Rect::from_min_size(Pos2::new(rect.left() + i as f32 * cell, rect.top()), Vec2::new(cell - 3.0, 22.0));
        p.rect_filled(r, CornerRadius::same(3), if i < on_gpu { GREEN } else { AMBER }.gamma_multiply(0.8));
    }
    p.text(
        Pos2::new(rect.left(), rect.top() + 34.0),
        Align2::LEFT_CENTER,
        format!("{on_gpu} of {total} layers in VRAM (green), {} in RAM on the CPU (amber)", total - on_gpu),
        FontId::proportional(11.0),
        MUTED,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_calculator_does_the_arithmetic() {
        // 3 billion parameters at 16 bits = 6 GB; at 8 bits = 3 GB.
        assert_eq!(fit(3.0, 16.0, 24.0).0, 6.0);
        assert_eq!(fit(8.0, 8.0, 24.0).0, 8.0);
        let (w, v) = fit(3.0, 4.8, 4.0);
        assert!((w - 1.8).abs() < 1e-4);
        assert_eq!(v, Fit::All);
    }

    #[test]
    fn the_verdict_follows_the_room_left() {
        assert_eq!(fit(3.0, 4.8, 4.0).1, Fit::All); // 1.8 GB in 3 GB of room
        assert_eq!(fit(7.0, 4.8, 4.0).1, Fit::Part); // 4.2 GB, room 3.0 (>= 30%)
        assert_eq!(fit(14.0, 16.0, 4.0).1, Fit::Little); // 28 GB
        assert_eq!(fit(1.0, 4.8, 1.0).1, Fit::Little); // no room at all
        for p in [1.0, 7.5, 32.0] {
            for b in [4.8, 8.5, 16.0] {
                for v in [0.0, 2.0, 24.0] {
                    let (w, _) = fit(p, b, v);
                    assert!(w.is_finite() && w > 0.0);
                }
            }
        }
    }

    #[test]
    fn the_defaults_describe_the_small_model_on_a_laptop_gpu() {
        let d = AiLearn::default();
        assert_eq!(d.params_b, 3.0);
        assert_eq!(PRECISIONS[d.bits_idx].0, "4-bit (Q4_K_M)");
        assert_eq!(fit(d.params_b, PRECISIONS[d.bits_idx].1, d.vram_gb).1, Fit::All);
    }

    #[test]
    fn what_the_page_says_about_this_app_matches_the_code() {
        // These constants are quoted in the text above; if the code changes, update the text.
        assert_eq!(crate::know_ingest::CHUNK_CHARS, 3_200);
        assert_eq!(crate::know_ingest::OVERLAP_CHARS, 480);
        assert_eq!(crate::knowledge::DEFAULT_MODEL, "nomic-embed-text");
        assert_eq!(crate::knowledge::min_score("nomic-embed-text"), 0.30);
        assert_eq!(crate::knowledge::query_prefix("nomic-embed-text"), "search_query: ");
    }
}
