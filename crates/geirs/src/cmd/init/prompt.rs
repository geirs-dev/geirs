//! The questions `geirs init` asks, behind a trait: [`Clack`] draws them in
//! the terminal with `cliclack`; tests answer them from a script.

use std::fmt;
use std::io;

use anyhow::Result;

/// One entry of a select or multi-select list.
#[derive(Debug, Clone)]
pub struct Choice {
    pub id: String,
    pub label: String,
    /// Shown next to the highlighted entry.
    pub hint: String,
}

impl Choice {
    pub fn new(id: impl Into<String>, hint: impl Into<String>) -> Self {
        let id = id.into();
        Choice {
            label: id.clone(),
            id,
            hint: short(&hint.into()),
        }
    }

    pub fn labelled(
        id: impl Into<String>,
        label: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Choice {
            id: id.into(),
            label: label.into(),
            hint: short(&hint.into()),
        }
    }
}

/// A hint short enough to sit on the same line as its entry.
/// The theme puts it in parentheses, so a parenthesized aside is dropped.
fn short(text: &str) -> String {
    const MAX: usize = 64;
    let text = text.split_once(" (").map_or(text, |(head, _)| head);
    if text.chars().count() <= MAX {
        return text.to_owned();
    }
    let cut: String = text.chars().take(MAX).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    format!("{}…", cut.trim_end_matches([',', ';', ':', '.']))
}

/// Checks an answer while it is typed: `Err` holds the message shown.
pub type Validator = Box<dyn Fn(&str) -> Result<(), String>>;

/// The user canceled (Ctrl-C or Esc): nothing is written.
#[derive(Debug)]
pub struct Cancelled;

impl fmt::Display for Cancelled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("canceled")
    }
}

impl std::error::Error for Cancelled {}

pub trait Prompter {
    fn intro(&mut self, title: &str) -> Result<()>;
    /// A heading for the questions that follow.
    fn section(&mut self, title: &str) -> Result<()>;
    fn info(&mut self, message: &str) -> Result<()>;
    fn warning(&mut self, message: &str) -> Result<()>;
    /// Starts a spinner; [`Prompter::stop`] replaces it with `message`.
    fn start(&mut self, message: &str);
    fn stop(&mut self, message: &str);
    fn select(&mut self, question: &str, choices: &[Choice], default: usize) -> Result<String>;
    fn multiselect(
        &mut self,
        question: &str,
        choices: &[Choice],
        initial: &[String],
        required: bool,
    ) -> Result<Vec<String>>;
    fn input(&mut self, question: &str, default: &str, validate: Validator) -> Result<String>;
    fn confirm(&mut self, question: &str, default: bool) -> Result<bool>;
    fn note(&mut self, title: &str, body: &str) -> Result<()>;
    fn outro(&mut self, message: &str) -> Result<()>;
    fn cancel(&mut self, message: &str) -> Result<()>;
}

/// `cliclack` on stderr.
#[derive(Default)]
pub struct Clack {
    spinner: Option<cliclack::ProgressBar>,
}

impl fmt::Debug for Clack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Clack").finish_non_exhaustive()
    }
}

/// Ctrl-C and Esc become [`Cancelled`].
fn answer<T>(result: io::Result<T>) -> Result<T> {
    result.map_err(|e| {
        if e.kind() == io::ErrorKind::Interrupted {
            anyhow::Error::new(Cancelled)
        } else {
            anyhow::Error::new(e)
        }
    })
}

impl Prompter for Clack {
    fn intro(&mut self, title: &str) -> Result<()> {
        Ok(cliclack::intro(title)?)
    }

    fn section(&mut self, title: &str) -> Result<()> {
        Ok(cliclack::log::step(console::style(title).bold())?)
    }

    fn info(&mut self, message: &str) -> Result<()> {
        Ok(cliclack::log::info(message)?)
    }

    fn warning(&mut self, message: &str) -> Result<()> {
        Ok(cliclack::log::warning(message)?)
    }

    fn start(&mut self, message: &str) {
        let spinner = cliclack::spinner();
        spinner.start(message);
        self.spinner = Some(spinner);
    }

    fn stop(&mut self, message: &str) {
        if let Some(spinner) = self.spinner.take() {
            spinner.stop(message);
        }
    }

    fn select(&mut self, question: &str, choices: &[Choice], default: usize) -> Result<String> {
        let mut select = cliclack::select(question);
        for c in choices {
            select = select.item(c.id.clone(), &c.label, &c.hint);
        }
        if let Some(c) = choices.get(default) {
            select = select.initial_value(c.id.clone());
        }
        answer(select.interact())
    }

    fn multiselect(
        &mut self,
        question: &str,
        choices: &[Choice],
        initial: &[String],
        required: bool,
    ) -> Result<Vec<String>> {
        let mut select = cliclack::multiselect(format!(
            "{question} {}",
            console::style("(space to toggle, enter to confirm)").dim()
        ));
        for c in choices {
            select = select.item(c.id.clone(), &c.label, &c.hint);
        }
        answer(
            select
                .initial_values(initial.to_vec())
                .required(required)
                .interact(),
        )
    }

    fn input(&mut self, question: &str, default: &str, validate: Validator) -> Result<String> {
        let mut input = cliclack::input(question);
        if !default.is_empty() {
            input = input.default_input(default);
        }
        let check = move |s: &String| validate(s.trim());
        let answer: String = answer(input.validate_interactively(check).interact())?;
        Ok(answer.trim().to_owned())
    }

    fn confirm(&mut self, question: &str, default: bool) -> Result<bool> {
        answer(
            cliclack::confirm(question)
                .initial_value(default)
                .interact(),
        )
    }

    fn note(&mut self, title: &str, body: &str) -> Result<()> {
        Ok(cliclack::note(title, body)?)
    }

    fn outro(&mut self, message: &str) -> Result<()> {
        Ok(cliclack::outro(message)?)
    }

    fn cancel(&mut self, message: &str) -> Result<()> {
        if let Some(spinner) = self.spinner.take() {
            spinner.cancel("");
        }
        Ok(cliclack::outro_cancel(message)?)
    }
}

/// Answers from a script, for tests: a select takes an id, a multi-select a
/// comma-separated list of ids, an input its text (empty for the default),
/// a confirm `y` or `n` (empty for the default). Every question asked is
/// logged.
#[cfg(test)]
#[derive(Debug, Default)]
pub struct Scripted {
    answers: std::collections::VecDeque<String>,
    pub asked: Vec<String>,
}

#[cfg(test)]
impl Scripted {
    pub fn new(answers: &[&str]) -> Self {
        Scripted {
            answers: answers.iter().map(|s| (*s).to_owned()).collect(),
            asked: Vec::new(),
        }
    }

    pub fn finished(&self) -> bool {
        self.answers.is_empty()
    }

    fn next(&mut self, question: &str) -> Result<String> {
        self.asked.push(question.to_owned());
        self.answers
            .pop_front()
            .ok_or_else(|| anyhow::anyhow!("no scripted answer for `{question}`"))
    }
}

#[cfg(test)]
impl Prompter for Scripted {
    fn intro(&mut self, _: &str) -> Result<()> {
        Ok(())
    }

    fn section(&mut self, title: &str) -> Result<()> {
        self.asked.push(format!("## {title}"));
        Ok(())
    }

    fn info(&mut self, _: &str) -> Result<()> {
        Ok(())
    }

    fn warning(&mut self, message: &str) -> Result<()> {
        self.asked.push(format!("! {message}"));
        Ok(())
    }

    fn start(&mut self, _: &str) {}

    fn stop(&mut self, _: &str) {}

    fn select(&mut self, question: &str, choices: &[Choice], default: usize) -> Result<String> {
        let a = self.next(question)?;
        if a.is_empty() {
            return Ok(choices[default].id.clone());
        }
        anyhow::ensure!(
            choices.iter().any(|c| c.id == a),
            "`{a}` is not a choice of `{question}`"
        );
        Ok(a)
    }

    fn multiselect(
        &mut self,
        question: &str,
        choices: &[Choice],
        initial: &[String],
        required: bool,
    ) -> Result<Vec<String>> {
        let a = self.next(question)?;
        let picked: Vec<String> = if a.is_empty() {
            initial.to_vec()
        } else {
            a.split(',').map(|s| s.trim().to_owned()).collect()
        };
        for p in &picked {
            anyhow::ensure!(
                choices.iter().any(|c| c.id == *p),
                "`{p}` is not a choice of `{question}`"
            );
        }
        anyhow::ensure!(!required || !picked.is_empty(), "`{question}` needs one");
        Ok(picked)
    }

    fn input(&mut self, question: &str, default: &str, validate: Validator) -> Result<String> {
        let a = self.next(question)?;
        let a = if a.is_empty() { default.to_owned() } else { a };
        validate(&a).map_err(|e| anyhow::anyhow!("`{question}`: {e}"))?;
        Ok(a)
    }

    fn confirm(&mut self, question: &str, default: bool) -> Result<bool> {
        match self.next(question)?.as_str() {
            "" => Ok(default),
            "y" => Ok(true),
            "n" => Ok(false),
            other => anyhow::bail!("`{other}` is not y or n"),
        }
    }

    fn note(&mut self, _: &str, body: &str) -> Result<()> {
        self.asked.push(body.to_owned());
        Ok(())
    }

    fn outro(&mut self, _: &str) -> Result<()> {
        Ok(())
    }

    fn cancel(&mut self, _: &str) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints_are_cut_at_a_word() {
        assert_eq!(short("short"), "short");
        let long = "pydantic v2 models with StrEnum enums, discriminated unions, and open enums and unions";
        let cut = short(long);
        assert!(cut.ends_with('…') && cut.chars().count() <= 65, "{cut}");
        assert!(long.starts_with(cut.trim_end_matches('…')), "{cut}");
        assert_eq!(
            short("Go module (go.mod, models in the root package)"),
            "Go module"
        );
    }
}
