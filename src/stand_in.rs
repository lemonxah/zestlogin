use crate::protocol::{News, Request, receive, send};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Info(&'static str),
    Error(&'static str),
    Secret(&'static str, &'static str),
    Visible(&'static str, &'static str),
    Refuse,
    Wait,
    Fail(&'static str),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Started {
    pub user: String,
    pub session: Option<String>,
}

#[derive(Clone, Default)]
pub struct StandIn {
    pub steps: Vec<Step>,
    pub touches: Option<Vec<Step>>,
    pub delay: Duration,
    pub started: Arc<Mutex<Option<Started>>>,
    pub begun: Arc<Mutex<Vec<String>>>,
    pub touched: Arc<Mutex<Vec<String>>>,
}

impl StandIn {
    pub fn with(steps: impl Into<Vec<Step>>) -> Self {
        Self {
            steps: steps.into(),
            ..Self::default()
        }
    }

    pub fn connect(&self) -> std::io::Result<UnixStream> {
        let (ours, theirs) = UnixStream::pair()?;
        let stand_in = self.clone();
        thread::spawn(move || stand_in.serve(ours));
        Ok(theirs)
    }

    fn serve(self, mut stream: UnixStream) -> std::io::Result<()> {
        let (user, steps) = match receive(&mut stream)? {
            Request::Begin { user } => {
                if let Ok(mut begun) = self.begun.lock() {
                    begun.push(user.clone());
                }
                (user, &self.steps)
            }
            Request::Touch { user } => {
                if let Ok(mut touched) = self.touched.lock() {
                    touched.push(user.clone());
                }
                match &self.touches {
                    Some(steps) => (user, steps),
                    None => return send(&mut stream, &News::Refused { reason: None }),
                }
            }
            _ => return Ok(()),
        };
        for step in steps {
            let (secret, prompt, right) = match *step {
                Step::Info(text) | Step::Error(text) => {
                    let error = matches!(step, Step::Error(_));
                    let text = text.into();
                    send(&mut stream, &News::Note { error, text })?;
                    continue;
                }
                Step::Wait => {
                    thread::sleep(self.delay);
                    continue;
                }
                Step::Refuse => return send(&mut stream, &News::Refused { reason: None }),
                Step::Fail(text) => {
                    let reason = Some(text.into());
                    return send(&mut stream, &News::Refused { reason });
                }
                Step::Secret(prompt, right) => (true, prompt, right),
                Step::Visible(prompt, right) => (false, prompt, right),
            };
            let prompt = prompt.into();
            send(&mut stream, &News::Ask { secret, prompt })?;
            let Request::Answer { text } = receive(&mut stream)? else {
                return Ok(());
            };
            thread::sleep(self.delay);
            if *text != right {
                return send(&mut stream, &News::Refused { reason: None });
            }
        }
        send(&mut stream, &News::Accepted)?;
        if let Request::Start { session } = receive(&mut stream)? {
            if let Ok(mut started) = self.started.lock() {
                *started = Some(Started { user, session });
            }
            send(&mut stream, &News::Started)?;
        }
        Ok(())
    }
}
