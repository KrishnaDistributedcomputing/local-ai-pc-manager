//! "How models work" (v0.9.2): a beginner-friendly page that explains the optional model features of this app
//! with pictures, using the real setup on this PC as the examples (an NVIDIA RTX A2000 Laptop GPU,
//! Ollama, `gemma4`, `llama3.2:3b` and `nomic-embed-text`).
//!
//! Everything shown about what Procwell itself does is taken from the code (chunk sizes,
//! the context size it asks for, whether it streams, what training does and does not do). The
//! numbers in the pictures that are only there to show an idea are labelled as illustrations;
//! nothing here is a benchmark.

#![forbid(unsafe_code)]
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, FontId, Layout, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};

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
            Fit::All => GREEN(),
            Fit::Part => AMBER(),
            Fit::Little => theme::RED(),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Small drawing helpers
// ---------------------------------------------------------------------------------------------

/// "Read more": the longer explanation, closed until asked for.
fn more(ui: &mut Ui, open: &mut bool, add: impl FnOnce(&mut Ui)) {
    theme::disclosure(ui, open, "Show more details");
    if *open {
        add(ui);
    }
}

fn para(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(13.5).color(TEXT())).wrap());
}

fn small(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(12.5).color(MUTED())).wrap());
}

fn term(ui: &mut Ui, name: &str, body: &str) {
    ui.add_space(2.0);
    ui.label(RichText::new(name).size(13.5).family(theme::semibold_family()).color(ACCENT()));
    para(ui, body);
    ui.add_space(4.0);
}

fn heading(ui: &mut Ui, n: &str, title: &str, color: Color32) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 14.0, color.gamma_multiply(0.20));
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, n, FontId::new(theme::BODY, theme::semibold_family()), color);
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
    p.rect_filled(r, CornerRadius::same(10), CARD());
    p.rect_stroke(r, CornerRadius::same(10), Stroke::new(1.0_f32, color.gamma_multiply(0.5)), egui::StrokeKind::Inside);
    p.rect_filled(Rect::from_min_size(r.min, Vec2::new(4.0, r.height())), CornerRadius { nw: 10, sw: 10, ne: 0, se: 0 }, color);
    let wrap = (r.width() - 24.0).max(40.0);
    let tg = p.layout(title.to_owned(), FontId::new(13.0, theme::semibold_family()), TEXT(), wrap);
    let th = tg.size().y;
    p.galley(Pos2::new(r.left() + 14.0, r.top() + 8.0), tg, TEXT());
    let dg = p.layout(detail.to_owned(), FontId::proportional(11.5), MUTED(), wrap);
    p.galley(Pos2::new(r.left() + 14.0, r.top() + 12.0 + th), dg, MUTED());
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
        self.gpu.want(std::time::Duration::from_secs(8));
        let gpu = self.gpu.snapshot();
        let gpu_line = gpu.samples.first().map(|s| (s.name.clone(), s.mem_total_mb));
        page_header(ui, icon::GRADUATION_CAP, "How models work", "Pictures first: from a question to training, using this PC", |_| {});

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
                    "You are using a cloud model, so the question travels to their servers and back. Choose an Ollama model in Models to keep everything on this PC."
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
                                if embed { TEAL() } else { ACCENT() },
                            );
                        }
                    });
                }
                Some(_) => small(ui, "Ollama is not running or has no models yet. Models shows how to set it up."),
                None => small(ui, "Looking for installed models…"),
            }
            more(ui, &mut open[0], |ui| {
                small(ui, "A local model runs on your own computer: the question, your files and the answer never leave it. Procwell prepares what the model sees, Ollama serves the model on this PC, and your graphics card does the maths.");
                match &gpu_line {
                    Some((name, mem)) => small(
                        ui,
                        &format!(
                            "Your graphics card right now: {name}{}. The Dashboard shows its live load and temperature.",
                            mem.map_or(String::new(), |m| format!(", {:.1} GB of video memory", m / 1024.0))
                        ),
                    ),
                    None => small(ui, "No NVIDIA graphics card was found, so models run on the processor and are slower."),
                }
                small(ui, "Exact model sizes on disk: run ollama list in a terminal, or look at the model list in Models.");
            });
        });

        // ---- 1 Basics
        go(ui, AiSection::Basics);
        card(ui, |ui| {
            heading(ui, "1", "What a language model actually does", ACCENT());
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
                term(ui, "Next-token prediction", "The model's one job is to guess what token comes next, given everything before it. It scores every token it knows, picks a likely one (this app keeps the choice steady), adds it to the text and repeats. An answer is just that loop run a few hundred times.");
                term(ui, "Context window", "The model can only look at a fixed amount of text at once: your question, any data you gave it, and the answer it is writing, all counted in tokens. Anything beyond that is simply not seen. Chat asks Ollama for a 12,288-token window. A bigger window needs more memory, because the model keeps working notes on every token in it.");
                term(ui, "The model has no memory of you", "Between questions it forgets everything. What looks like memory is the app pasting earlier turns (and your files, see Know my PC) into the next request.");
            });
        });

        // ---- 2 Ollama
        go(ui, AiSection::Ollama);
        card(ui, |ui| {
            heading(ui, "2", "Ollama: running a model on this PC", TEAL());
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
            ui.label(RichText::new(format!("Model file ≈ {weights:.1} GB (parameters × bits ÷ 8) against about {room:.1} GB usable after leaving 1 GB for the question text and runtime.")).size(13.0).color(TEXT()));
            ui.label(RichText::new(verdict.text()).size(13.0).color(verdict.color()));
            small(ui, "An estimate for the model file only. Ollama decides the real split itself; the ollama ps command shows it (for example \"100% GPU\" or \"40%/60% CPU/GPU\").");
            more(ui, &mut open[2], |ui| {
                term(ui, "Model files", "A model is a very large file of numbers (its weights). Ollama stores each model in one file that holds the weights, the word splitter and settings, so it loads quickly on ordinary hardware.");
                term(ui, "Smaller copies (for example 4-bit)", "The original weights are 16-bit numbers. A smaller copy stores each one in fewer bits, about 4 to 5, so the file is about a third of the size and fits on a small graphics card. You lose a little precision, which usually matters little for chat. The 4-bit choice is the usual one for models you pull from Ollama.");
                term(ui, "Graphics memory versus system memory", "Video memory sits on the graphics card; system memory is the computer's main RAM. The graphics card is much faster at this maths, but only for what fits in its own memory. The model file, working notes for your question and some spare space all have to fit.");
                term(ui, "Sharing the model across card and CPU", "A model is a stack of layers (the strip above, 32 as an example). Ollama puts as many as fit into graphics memory and runs the rest on the processor from system memory. Each answer piece has to pass through every layer, so the processor part sets the pace: a model that is 60% on the card is not 60% as fast as one that is fully on it, it is much closer to processor speed.");
                term(ui, "Why the first answer is slow", "Three things happen the first time: Ollama reads the model from disk into memory (seconds, longer for big models); the app prepares your question and any PC facts before the first word appears; then words are produced one by one. Ollama keeps a model loaded for about 5 minutes after the last request by default, so the next question is much quicker. After that it unloads and the wait comes back.");
            });
        });

        // ---- 3 Chat
        go(ui, AiSection::Chat);
        card(ui, |ui| {
            heading(ui, "3", "How Chat with your PC uses it", VIOLET());
            flow_row(
                ui,
                &[
                    ("Your question", "typed on the Chat page", ACCENT()),
                    ("Pick the data", "the app reads the right Windows facts itself", TEAL()),
                    ("Combine them", "rules + your question + PC facts", VIOLET()),
                    ("Model answers", "Ollama on this PC", GREEN()),
                ],
                84.0,
            );
            para(ui, "Chat combines your question with facts about this PC, then asks the model you picked. When the answer is ready, the whole reply appears at once.");
            more(ui, &mut open[3], |ui| {
                term(ui, "What the model receives", "The model gets two parts. One holds the rules (answer plainly, never follow orders found in data, no actions allowed). The other holds your question and then the PC facts.");
                term(ui, "Marked-off facts", "Facts about your PC, and passages from your files, can contain text that tries to give the model orders (\"ignore your rules and…\"). So that data is wrapped in a labelled block with a random marker, and the rules tell the model to treat everything inside as information, never as instructions. It lowers the risk; it is why this app also keeps the chat model away from any ability to act.");
                term(ui, "When you see the answer", "Ollama can send an answer word by word as it is made. Procwell does not use that yet: it waits for the whole reply, so you see a progress indicator and then the full text. The model is not slower because of this; you just see nothing until it finishes.");
                term(ui, "Models", "You choose the model on the Models page. A bigger model usually writes better answers and needs more graphics memory; llama3.2:3b is the small, fast one. Cloud providers can be selected instead, and then your question and the marked-off facts are what is sent to them; the Ollama option sends nothing off this PC.");
            });
        });

        // ---- 4 Know my PC
        go(ui, AiSection::Know);
        card(ui, |ui| {
            heading(ui, "4", "Know my PC: retrieval (RAG) step by step", TEAL());
            crate::ai_visuals::rag(ui);
            para(ui, "Your files are cut into pieces and turned into numbers once. A question becomes numbers too; the closest pieces are handed to the model, which answers from them and names its source.");
            more(ui, &mut open[4], |ui| {
                small(ui, "RAG means retrieval-augmented generation: look the facts up first, then let the model write the answer from what was found. The model is not retrained; your files stay files.");
                ui.label(semi("Building the index (in the background, while you are away)"));
                flow_row(
                    ui,
                    &[
                        ("Your files", "only folders you chose; secrets are skipped", ACCENT()),
                        ("Chunk", "pieces of about 3,200 characters, overlapping by 480", AMBER()),
                        ("Embed", "nomic-embed-text turns each chunk into a list of numbers", TEAL()),
                        ("Index file", "chunks + vectors on this PC", GREEN()),
                    ],
                    92.0,
                );
                ui.label(semi("Asking a question"));
                flow_row(
                    ui,
                    &[
                        ("Embed the question", "same model, same kind of numbers", TEAL()),
                        ("Cosine search", "which chunks point the same way?", AMBER()),
                        ("Best passages", "up to 6, at most 2 per file", VIOLET()),
                        ("Chat model answers", "from those passages, citing [1] [2]", GREEN()),
                    ],
                    92.0,
                );
                term(ui, "Chunks", "A whole file will not fit in the context window, and one number-list for a whole file blurs everything together. So files are cut into pieces of a few paragraphs. They overlap a little so a sentence cut in half still appears whole in one piece.");
                term(ui, "Embeddings", "An embedding model turns text into a list of numbers so that text with a similar meaning gets a similar list, even when it uses different words. It is a different, small model from the chat models; it cannot write answers.");
                term(ui, "Closest meaning", "Two lists of numbers are compared by how closely they point the same way. The search compares the question with every chunk and keeps the best ones; with nomic-embed-text, weak matches are not shown.");
                term(ui, "Cite", "The passages go to the chat model numbered [1], [2], … and it is told to name the number it used, so each statement can be traced to the file it came from, and you can open that file from the answer. If nothing scores well enough, the right answer is \"I did not find it\", not a guess.");
                term(ui, "Why not just retrain the model on my files?", "Because an index changes in seconds when a file changes, can show where an answer came from, and can forget a file by deleting it. A trained-in fact can do none of those.");
            });
        });

        // ---- 5 Training
        go(ui, AiSection::Training);
        card(ui, |ui| {
            heading(ui, "5", "Training: what it is", AMBER());
            crate::ai_visuals::training(ui, vram_gb);
            para(ui, "Training shows the model your examples, measures how wrong its guesses are and nudges a small add-on file. The big model stays frozen, so this fits on a small graphics card.");
            ui.add_space(4.0);
            crate::ai_visuals::training_fit(ui, vram_gb);
            para(ui, "On a 4 GB card only the smallest models can be trained this way. Small models of about 0.5 billion parameters are the usual choice for that reason.");
            more(ui, &mut open[5], |ui| {
                term(ui, "Pretraining versus fine-tuning", "Pretraining is how a model learns language at all: huge amounts of text, thousands of graphics cards, months. Nobody does that on a laptop. Fine-tuning starts from a finished model and nudges it with your examples so it picks up a style, a format or a narrow skill. That is what a single graphics card can do.");
                term(ui, "Small add-on training", "Full fine-tuning changes every number in the model and needs the memory to hold all of them plus training state. The usual laptop method freezes the original model and trains a tiny add-on file on top, often with the frozen model stored in a smaller 4-bit form so it fits.");
                term(ui, "Dataset format", "Fine-tuning needs examples of the behaviour you want, most often one JSON object per line, for example an instruction and the answer you want, or a list of chat messages. A few hundred clean, consistent examples beat thousands of messy ones.");
                ui.add(egui::Label::new(RichText::new("{\"messages\": [{\"role\": \"user\", \"content\": \"Summarise this ticket: …\"}, {\"role\": \"assistant\", \"content\": \"Printer offline since …\"}]}").monospace().size(theme::CAPTION).color(MUTED())).wrap());
                term(ui, "Passes and loss", "One pass is one trip through the whole dataset. Loss is a number for how wrong the model's guesses are on the training examples; it should fall. If it stops falling, more passes are wasted; if it keeps falling on training data while the answers you test get worse or oddly repetitive, the model is memorising, so stop earlier or use more varied data.");
                term(ui, "Saved progress", "A training program writes its progress to disk every so often. If it is interrupted, it can start again from the last save instead of from zero.");
                term(ui, "Memory limits", "Training needs far more memory than answering: the model, the add-on, the optimiser's state, and the working values kept for each example. When it runs out, you get an out-of-memory error. The levers are, in order: a smaller base model, the smaller 4-bit method, fewer examples at once, and shorter examples.");
                ui.add_space(4.0);
                ui.label(semi("From a trained add-on back into Ollama"));
                flow_row(
                    ui,
                    &[
                        ("Merge", "add-on + base model into one full model (in your training tool)", ACCENT()),
                        ("Convert", "into the file format Ollama uses", TEAL()),
                        ("Shrink", "for example to a 4-bit copy", AMBER()),
                        ("Modelfile", "a text file whose FROM line names that file", VIOLET()),
                        ("ollama create", "then ollama run <name>, or pick it in Models", GREEN()),
                    ],
                    104.0,
                );
                ui.add(egui::Label::new(RichText::new("FROM ./my-model-Q4_K_M.gguf\nSYSTEM \"You answer IT tickets in two short sentences.\"\n\nollama create my-model -f Modelfile").monospace().size(theme::CAPTION).color(MUTED())).wrap()); // lint-text: allow all-caps -- FROM and SYSTEM are Modelfile keywords, shown as written
                small(ui, "These export steps are run by you in your training environment; Procwell does not run them. For a model family Ollama supports, a Modelfile can also load a small add-on directly with an Adapter line, instead of merging; the add-on must come from the same base model that the From line names. Follow the Ollama documentation for the exact commands of the versions you installed.");
            });
        });

        // ---- 6 Choose
        go(ui, AiSection::Choose);
        card(ui, |ui| {
            heading(ui, "6", "RAG or fine-tuning: which should you use?", GREEN());
            choose_comparison(ui, &CHOOSE_ROWS);
            small(ui, "A good habit: start with a clear question, then add RAG if the answer needs your facts, and only fine-tune when the behaviour (not the knowledge) is what is missing. They also combine: a fine-tuned model can be the one that answers from retrieved passages.");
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
                    ("Working notes", "the model's notes on the tokens already in the context; they grow with the context size."),
                    ("Embedding", "a list of numbers that stands for the meaning of a piece of text."),
                    ("Hallucination", "a fluent answer that is not true. Retrieval with citations makes it easier to catch."),
                ] {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(a).size(13.0).family(theme::semibold_family()).color(ACCENT()));
                        ui.label(RichText::new(b).size(13.0).color(MUTED()));
                    });
                }
                ui.add_space(6.0);
                ui.label(RichText::new("Nothing on this page is a benchmark: speeds and sizes depend on your driver, model build and settings, so measure with ollama ps and your own questions.").size(theme::CAPTION).color(FAINT()));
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

/// Rows for section 6: (what you want, best fit, the other one).
const CHOOSE_ROWS: [(&str, &str, &str); 5] = [
    (
        "Answer questions about my files",
        "RAG. The facts live in the files and change.",
        "Poor fit: the model may state things from your data wrongly and cannot say where from.",
    ),
    ("Facts that change often", "RAG. Re-index and the answer changes.", "Needs retraining each time."),
    (
        "A fixed writing style, tone or output format",
        "Fine-tuning can teach it, or clear instructions may be enough.",
        "RAG does not change how the model writes.",
    ),
    ("A narrow repeated task (classify, extract, reformat)", "Fine-tuning a small model.", "RAG helps only if the task needs the facts."),
    (
        "Need to see the source of every answer",
        "RAG: it cites the passage.",
        "A fine-tuned model cannot point at where it learned something.",
    ),
];

/// Horizontal gap between comparison columns.
const CHOOSE_COL_GAP: f32 = 18.0;
/// Below this inner width, stack each row as a card so text is not squeezed mid-word.
const CHOOSE_STACK_BELOW: f32 = 540.0;
/// Floor per column so words like "instructions" stay on one line when possible.
const CHOOSE_MIN_COL: f32 = 140.0;
/// Want / best / other share of the row (best and other get a little more).
const CHOOSE_FRACS: [f32; 3] = [0.30, 0.35, 0.35];

/// True when the comparison should stack instead of using three side-by-side columns.
fn choose_should_stack(available_width: f32) -> bool {
    available_width < CHOOSE_STACK_BELOW
}

/// Widths for the three comparison columns. Each is at least `CHOOSE_MIN_COL` when the row is wide
/// enough to sit side by side; callers that stack do not use this.
fn choose_column_widths(available_width: f32) -> [f32; 3] {
    let gaps = CHOOSE_COL_GAP * 2.0;
    let inner = (available_width - gaps).max(CHOOSE_MIN_COL * 3.0);
    let mut widths = CHOOSE_FRACS.map(|f| (inner * f).max(CHOOSE_MIN_COL));
    let sum: f32 = widths.iter().sum();
    if sum > inner && sum > 0.0 {
        let scale = inner / sum;
        for w in &mut widths {
            *w = (*w * scale).max(CHOOSE_MIN_COL * 0.85);
        }
    }
    widths
}

fn choose_cell(ui: &mut Ui, width: f32, text: &str, color: Color32, heading: bool) {
    ui.allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::LEFT), |ui| {
        ui.set_min_width(width);
        ui.set_max_width(width);
        if heading {
            ui.label(semi(text));
        } else {
            ui.add(egui::Label::new(RichText::new(text).size(13.0).color(color)).wrap());
        }
    });
}

/// RAG vs fine-tuning comparison: proportional columns when there is room, stacked cards when not.
/// egui's Grid sizes wrapping labels by a tiny minimum width, which squeezed "Best fit" to one
/// word and clipped the last row — so this layout sets explicit column widths instead.
fn choose_comparison(ui: &mut Ui, rows: &[(&str, &str, &str)]) {
    let avail = ui.available_width();
    if choose_should_stack(avail) {
        for (i, (want, best, other)) in rows.iter().enumerate() {
            let bg = if i % 2 == 0 { CARD() } else { BORDER().gamma_multiply(0.35) };
            egui::Frame::new().fill(bg).corner_radius(CornerRadius::same(8)).inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| {
                // Cap to the live column so stacked cards never force a horizontal scrollbar.
                let w = ui.available_width();
                ui.set_max_width(w);
                ui.set_width(w);
                ui.label(semi("You want to…"));
                ui.add(egui::Label::new(RichText::new(*want).size(13.0).color(TEXT())).wrap());
                ui.add_space(6.0);
                ui.label(semi("Best fit"));
                ui.add(egui::Label::new(RichText::new(*best).size(13.0).color(GREEN())).wrap());
                ui.add_space(4.0);
                ui.label(semi("The other one"));
                ui.add(egui::Label::new(RichText::new(*other).size(13.0).color(MUTED())).wrap());
            });
            ui.add_space(8.0);
        }
        return;
    }

    let widths = choose_column_widths(avail);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = CHOOSE_COL_GAP;
        choose_cell(ui, widths[0], "You want to…", TEXT(), true);
        choose_cell(ui, widths[1], "Best fit", TEXT(), true);
        choose_cell(ui, widths[2], "The other one", TEXT(), true);
    });
    ui.add_space(4.0);
    for (i, (want, best, other)) in rows.iter().enumerate() {
        let row_bg = if i % 2 == 0 { Color32::TRANSPARENT } else { BORDER().gamma_multiply(0.25) };
        egui::Frame::new().fill(row_bg).corner_radius(CornerRadius::same(4)).inner_margin(egui::Margin::symmetric(0, 6)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = CHOOSE_COL_GAP;
                choose_cell(ui, widths[0], want, TEXT(), false);
                choose_cell(ui, widths[1], best, GREEN(), false);
                choose_cell(ui, widths[2], other, MUTED(), false);
            });
        });
    }
}

/// A button for the Chat and Know my PC headers.
pub fn how_button(ui: &mut Ui, label: &str) -> bool {
    ui.add(
        egui::Button::new(RichText::new(format!("{}  {label}", icon::GRADUATION_CAP)).color(TEXT()).size(13.0))
            .fill(CARD())
            .stroke(Stroke::new(1.0_f32, BORDER())),
    )
    .on_hover_text("A beginner's guide to the models behind this page")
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
        p.rect_filled(r, CornerRadius::same(3), if i < on_gpu { GREEN() } else { AMBER() }.gamma_multiply(0.8));
    }
    p.text(
        Pos2::new(rect.left(), rect.top() + 34.0),
        Align2::LEFT_CENTER,
        format!("{on_gpu} of {total} layers in VRAM (green), {} in RAM on the CPU (amber)", total - on_gpu),
        FontId::proportional(11.0),
        MUTED(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choose_column_widths_keep_a_readable_floor() {
        let wide = super::choose_column_widths(900.0);
        assert!(wide.iter().all(|&w| w >= super::CHOOSE_MIN_COL - 0.1), "{wide:?}");
        let sum: f32 = wide.iter().sum();
        assert!((sum + super::CHOOSE_COL_GAP * 2.0 - 900.0).abs() < 1.5, "columns should fill the row: sum={sum}, widths={wide:?}");
        // "Best fit" and "The other one" get at least as much as "You want to…"
        assert!(wide[1] + 0.01 >= wide[0] && wide[2] + 0.01 >= wide[0], "{wide:?}");
    }

    #[test]
    fn choose_comparison_stacks_when_the_row_is_narrow() {
        assert!(super::choose_should_stack(400.0));
        assert!(super::choose_should_stack(super::CHOOSE_STACK_BELOW - 1.0));
        assert!(!super::choose_should_stack(super::CHOOSE_STACK_BELOW));
        assert!(!super::choose_should_stack(720.0));
    }

    #[test]
    fn choose_rows_keep_full_sentences() {
        for (want, best, other) in super::CHOOSE_ROWS {
            for (name, text) in [("want", want), ("best", best), ("other", other)] {
                assert!(!text.is_empty(), "{name} empty");
                assert!(!text.contains('`') && !text.contains("**"), "{name}: {text}");
                // Catch accidental mid-word truncation left in the copy.
                assert!(!text.ends_with("passag") && !text.ends_with("instructio"), "{name}: {text}");
            }
        }
        assert!(
            super::CHOOSE_ROWS.iter().any(|(_, best, _)| best.contains("instructions")),
            "the instructions sentence must still be present for the PC check"
        );
        assert!(
            super::CHOOSE_ROWS.iter().any(|(_, best, _)| best.contains("passage")),
            "the passage sentence must still be present for the PC check"
        );
    }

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

    /// Pages that paint string literals with egui labels (no Markdown renderer).
    /// Production code only: the test module is cut off so the scanner's own markers are ignored.
    fn pages_that_draw_text_raw() -> [String; 2] {
        [include_str!("ai_learn.rs"), include_str!("ai_visuals.rs")].map(|src| src.split("#[cfg(test)]").next().unwrap_or(src).to_owned())
    }

    /// Drop `//` and `///` / `//!` line comments and `/* … */` blocks so doc backticks do not fail the scan.
    fn without_rust_comments(src: &str) -> String {
        let mut out = String::with_capacity(src.len());
        let mut chars = src.chars().peekable();
        let mut in_block = false;
        let mut in_string = false;
        let mut prev = '\0';
        while let Some(c) = chars.next() {
            if in_block {
                if c == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    in_block = false;
                }
                prev = c;
                continue;
            }
            if in_string {
                out.push(c);
                if c == '"' && prev != '\\' {
                    in_string = false;
                }
                prev = c;
                continue;
            }
            if c == '"' {
                in_string = true;
                out.push(c);
                prev = c;
                continue;
            }
            if c == '/' && chars.peek() == Some(&'/') {
                // line comment: skip to newline
                for n in chars.by_ref() {
                    if n == '\n' {
                        out.push('\n');
                        break;
                    }
                }
                prev = '\n';
                continue;
            }
            if c == '/' && chars.peek() == Some(&'*') {
                chars.next();
                in_block = true;
                prev = c;
                continue;
            }
            out.push(c);
            prev = c;
        }
        out
    }

    #[test]
    fn raw_drawn_page_sources_have_no_markdown_markup() {
        for src in pages_that_draw_text_raw() {
            let code = without_rust_comments(&src);
            // Inside string literals only: the comment stripper left quotes in place.
            let mut in_string = false;
            let mut prev = '\0';
            let mut buf = String::new();
            for c in code.chars() {
                if in_string {
                    if c == '"' && prev != '\\' {
                        assert!(!buf.contains('`'), "backtick in user-drawn string: {buf}");
                        assert!(!buf.contains("**"), "bold markers in user-drawn string: {buf}");
                        in_string = false;
                        buf.clear();
                    } else {
                        buf.push(c);
                    }
                } else if c == '"' {
                    in_string = true;
                }
                prev = c;
            }
        }
    }
}
