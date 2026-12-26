#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TranslationJob {
    pub from: Option<String>,
    pub to: Option<String>,
    pub page: Option<String>,
    pub sample: String,
    pub texts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranslationFailure {
    UnknownLanguage,
    SameLanguage(String),
    NotInstalled { from: String, to: String },
    Unsupported { from: String, to: String },
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Translated {
    Started { from: String, to: String },
    Text { index: usize, text: String },
    Ended(Result<(), TranslationFailure>),
}

pub const TRANSLATES: bool = cfg!(orbweave_translation);

pub fn translate(job: &TranslationJob, listener: impl FnMut(Translated) -> bool + Send + 'static) {
    #[cfg(orbweave_translation)]
    crate::macos::translate(job, Box::new(listener));
    #[cfg(not(orbweave_translation))]
    {
        let _ = job;
        let mut listener = listener;
        listener(Translated::Ended(Err(TranslationFailure::Other("this system has no translator".into()))));
    }
}

#[cfg_attr(not(orbweave_translation), allow(dead_code))]
pub(crate) fn ending(result: &str) -> Result<(), TranslationFailure> {
    let (reason, rest) = result.split_once(' ').unwrap_or((result, ""));
    let pair = || {
        let (from, to) = rest.split_once(' ').unwrap_or((rest, ""));
        (from.to_owned(), to.to_owned())
    };
    Err(match reason {
        "" => return Ok(()),
        "unknown_language" => TranslationFailure::UnknownLanguage,
        "same_language" => TranslationFailure::SameLanguage(rest.to_owned()),
        "not_installed" => {
            let (from, to) = pair();
            TranslationFailure::NotInstalled { from, to }
        }
        "unsupported" => {
            let (from, to) = pair();
            TranslationFailure::Unsupported { from, to }
        }
        _ => TranslationFailure::Other(rest.to_owned()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endings_name_their_languages() {
        assert_eq!(ending(""), Ok(()));
        assert_eq!(ending("same_language en"), Err(TranslationFailure::SameLanguage("en".into())));
        assert_eq!(ending("not_installed fr en"), Err(TranslationFailure::NotInstalled { from: "fr".into(), to: "en".into() }));
        assert_eq!(ending("failed out of memory"), Err(TranslationFailure::Other("out of memory".into())));
    }

    #[cfg(orbweave_translation)]
    #[test]
    fn text_in_the_wanted_language_is_refused() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sample = "The spider spins a new web every evening and eats the old one before the morning.".to_owned();
        let job = TranslationJob { to: Some("en".into()), sample, texts: vec!["The spider".into()], ..TranslationJob::default() };
        translate(&job, move |answer| sender.send(answer).is_ok());
        let answer = receiver.recv_timeout(std::time::Duration::from_secs(30)).expect("an answer");
        assert_eq!(answer, Translated::Ended(Err(TranslationFailure::SameLanguage("en".into()))));
    }
}
