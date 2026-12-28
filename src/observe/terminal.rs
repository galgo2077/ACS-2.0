use std::{
    error::Error,
    fmt,
    io::{self, IsTerminal, Stdout},
    time::{Duration, Instant, SystemTime},
};

use crossterm::{
    cursor::{Hide, Show},
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::CrosstermBackend,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap},
    Frame, Terminal,
};

use super::{
    model::{safe_label, Activity},
    AgentState, SessionSnapshot, Snapshot, SnapshotSource,
};
use crate::contracts::{error::ErrorKind, session::SessionBinding};

const REFRESH: Duration = Duration::from_secs(1);
const BACKGROUND: Color = Color::Rgb(14, 19, 27);
const TEXT: Color = Color::Rgb(215, 226, 236);
const MUTED: Color = Color::Rgb(142, 162, 182);
const ACCENT: Color = Color::Rgb(90, 224, 198);
const WARNING: Color = Color::Rgb(255, 167, 125);

#[derive(Debug)]
pub enum MonitorError {
    Terminal(io::Error),
    Source(ErrorKind),
}

impl fmt::Display for MonitorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Terminal(error) => write!(f, "monitor terminal: {error}"),
            Self::Source(kind) => write!(f, "monitor snapshot unavailable ({kind:?})"),
        }
    }
}

impl Error for MonitorError {}

impl From<io::Error> for MonitorError {
    fn from(error: io::Error) -> Self {
        Self::Terminal(error)
    }
}

/// Proposed `acs monitor` entry point. Owns the foreground terminal for the
/// duration of the call. No sampler or input thread is owned by the monitor.
pub fn run(source: &mut impl SnapshotSource) -> Result<(), MonitorError> {
    let mut output = io::stdout();
    if !output.is_terminal() || !io::stdin().is_terminal() {
        return Err(io::Error::new(
            io::ErrorKind::NotConnected,
            "an interactive terminal is required",
        )
        .into());
    }

    let mut restore = Restore::default();
    let result = (|| {
        restore.raw = true;
        enable_raw_mode()?;
        restore.screen = true;
        execute!(output, EnterAlternateScreen, Hide)?;
        let mut terminal = Terminal::new(CrosstermBackend::new(output))?;
        drive(
            source,
            REFRESH,
            |snapshot, screen| {
                terminal
                    .draw(|frame| screen.render(frame, snapshot, SystemTime::now()))
                    .map(|_| ())
            },
            |timeout| event::poll(timeout)?.then(event::read).transpose(),
        )
    })();
    let restored = restore.finish();
    result.and(restored.map_err(MonitorError::from))
}

#[derive(Default)]
struct Restore {
    raw: bool,
    screen: bool,
}

impl Restore {
    fn finish(&mut self) -> io::Result<()> {
        let mut output: Stdout = io::stdout();
        let leave = if self.screen {
            let result = execute!(output, LeaveAlternateScreen);
            let show = execute!(output, Show);
            let result = result.and(show);
            self.screen = result.is_err();
            result
        } else {
            Ok(())
        };
        let raw = if self.raw {
            let result = disable_raw_mode();
            self.raw = result.is_err();
            result
        } else {
            Ok(())
        };
        leave.and(raw)
    }
}

impl Drop for Restore {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

pub(super) fn drive(
    source: &mut impl SnapshotSource,
    refresh: Duration,
    mut draw: impl FnMut(&Snapshot, &mut Screen) -> io::Result<()>,
    mut wait: impl FnMut(Duration) -> io::Result<Option<Event>>,
) -> Result<(), MonitorError> {
    let mut screen = Screen::default();
    let mut snapshot = read_snapshot(source)?;
    let mut deadline = Instant::now() + refresh;
    screen.sync(&snapshot);
    draw(&snapshot, &mut screen)?;

    loop {
        let event = wait(deadline.saturating_duration_since(Instant::now()))?;
        let mut redraw = matches!(event, Some(Event::Resize(..)));
        if let Some(Event::Key(key)) = event {
            if key.kind != KeyEventKind::Release {
                if key.code == KeyCode::Char('q')
                    || (key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL))
                {
                    return Ok(());
                }
                redraw |= screen.key(key.code, &snapshot);
            }
        }
        if Instant::now() >= deadline {
            snapshot = read_snapshot(source)?;
            deadline = Instant::now() + refresh;
            screen.sync(&snapshot);
            redraw = true;
        }
        if redraw {
            draw(&snapshot, &mut screen)?;
        }
    }
}

fn read_snapshot(source: &mut impl SnapshotSource) -> Result<Snapshot, MonitorError> {
    source
        .snapshot()
        .map_err(|error| MonitorError::Source(error.kind))
}

#[derive(Default)]
pub(super) struct Screen {
    selected: Option<SessionBinding>,
    detail: bool,
    scroll: u16,
    list: ListState,
}

impl Screen {
    fn sync(&mut self, snapshot: &Snapshot) {
        let index = snapshot
            .sessions
            .iter()
            .position(|entry| Some(&entry.binding) == self.selected.as_ref());
        if index.is_none() {
            self.detail = false;
            self.scroll = 0;
        }
        self.select(index.unwrap_or(0), snapshot);
    }

    fn select(&mut self, index: usize, snapshot: &Snapshot) {
        self.selected = snapshot
            .sessions
            .get(index)
            .map(|entry| entry.binding.clone());
        self.list.select(self.selected.as_ref().map(|_| index));
    }

    fn key(&mut self, key: KeyCode, snapshot: &Snapshot) -> bool {
        let Some(index) = self.list.selected() else {
            return false;
        };
        match key {
            KeyCode::Enter | KeyCode::Right => self.detail = true,
            KeyCode::Esc | KeyCode::Left => {
                self.detail = false;
                self.scroll = 0;
            }
            KeyCode::Up if self.detail => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::Down if self.detail => self.scroll = self.scroll.saturating_add(1),
            KeyCode::PageUp if self.detail => self.scroll = self.scroll.saturating_sub(8),
            KeyCode::PageDown if self.detail => self.scroll = self.scroll.saturating_add(8),
            KeyCode::Up => self.select(index.saturating_sub(1), snapshot),
            KeyCode::Down => self.select((index + 1).min(snapshot.sessions.len() - 1), snapshot),
            _ => return false,
        }
        true
    }

    pub(super) fn render(&mut self, frame: &mut Frame<'_>, snapshot: &Snapshot, now: SystemTime) {
        let area = frame.area();
        frame.render_widget(
            Block::default().style(Style::default().bg(BACKGROUND).fg(TEXT)),
            area,
        );
        let header_height = if area.height >= 12 { 4 } else { 1 };
        let [header, body, footer] = Layout::vertical([
            Constraint::Length(header_height),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .areas(area);
        let resources = snapshot.processes;
        let cpu = resources
            .cpu_percent
            .filter(|value| value.is_finite() && *value >= 0.0)
            .map(|value| format!("{value:.1}%"))
            .unwrap_or_else(|| "unknown".into());
        let rss = resources
            .rss_bytes
            .map(|bytes| format!("{:.1} MiB", bytes as f64 / 1_048_576.0))
            .unwrap_or_else(|| "unknown".into());
        let title = Line::styled(
            " ACS MONITOR",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        );
        let resources = [
            Line::raw(format!(
                "Process tree  /  {} processes",
                value(resources.processes)
            )),
            Line::raw(format!("CPU {cpu}  /  RSS {rss}")),
        ];
        frame.render_widget(
            Paragraph::new(vec![
                title,
                Line::raw(format!(
                    "{} sessions  /  {} clients",
                    snapshot.sessions.len(),
                    value(snapshot.connected_clients)
                )),
                resources[0].clone(),
                resources[1].clone(),
            ]),
            header,
        );
        let compact_resources = (header_height == 1).then_some(resources);

        let wide = body.width >= 86;
        if wide {
            let [list, detail] =
                Layout::horizontal([Constraint::Length(31), Constraint::Min(0)]).areas(body);
            self.render_list(frame, list, snapshot);
            self.render_detail(frame, detail, snapshot, now, compact_resources);
        } else if self.detail {
            self.render_detail(frame, body, snapshot, now, compact_resources);
        } else {
            self.render_list(frame, body, snapshot);
        }
        let help = if self.detail {
            " ↑↓ Scroll  Esc Back  q Quit"
        } else {
            " ↑↓ Select  Enter Open  q Quit"
        };
        frame.render_widget(
            Paragraph::new(help).style(Style::default().fg(MUTED)),
            footer,
        );
    }

    fn render_list(&mut self, frame: &mut Frame<'_>, area: Rect, snapshot: &Snapshot) {
        let block = panel(" Sessions ");
        if snapshot.sessions.is_empty() {
            frame.render_widget(Paragraph::new(" No sessions").block(block), area);
            return;
        }
        let rows = snapshot.sessions.iter().map(|session| {
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!("{:<8}", state_label(session.state)),
                    state_style(session.state),
                ),
                Span::raw(safe_label(&session.binding.thread_id.0)),
            ]))
        });
        frame.render_stateful_widget(
            List::new(rows)
                .block(block)
                .highlight_symbol("› ")
                .highlight_style(Style::default().bg(Color::Rgb(33, 52, 65))),
            area,
            &mut self.list,
        );
    }

    fn render_detail(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        snapshot: &Snapshot,
        now: SystemTime,
        resources: Option<[Line<'static>; 2]>,
    ) {
        let block = panel(" Agent ");
        let Some(session) = self
            .list
            .selected()
            .and_then(|index| snapshot.sessions.get(index))
        else {
            frame.render_widget(block, area);
            return;
        };
        let inner = block.inner(area);
        let mut lines = detail_lines(session, now);
        lines.extend(resources.into_iter().flatten());
        let details = Paragraph::new(lines).wrap(Wrap { trim: true });
        let maximum = details
            .line_count(inner.width)
            .saturating_sub(usize::from(inner.height))
            .min(usize::from(u16::MAX)) as u16;
        self.scroll = self.scroll.min(maximum);
        frame.render_widget(details.block(block).scroll((self.scroll, 0)), area);
    }
}

fn panel(title: &'static str) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(MUTED))
        .title(Line::styled(
            title,
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ))
}

fn detail_lines(session: &SessionSnapshot, now: SystemTime) -> Vec<Line<'static>> {
    let activity = Activity::from_session(session);
    let counters = activity.counters;
    let task = match session.state {
        AgentState::Active => activity
            .operation
            .map(safe_label)
            .unwrap_or_else(|| "unknown".into()),
        AgentState::Idle | AgentState::Exited => "none".into(),
        AgentState::Unknown => "unknown".into(),
    };
    let error = activity
        .last_error
        .map(|error| format!("{:?} · {}", error.kind, safe_label(&error.message)))
        .unwrap_or_else(|| "none reported".into());
    let (recovery, wake) = activity
        .recovery
        .map(|(state, wake)| {
            use crate::contracts::platform::WakeState;
            use WakeState::*;
            let wake = match (state, wake) {
                (Recovered | Cancelled, _) => "none".into(),
                (_, Some(time)) => match time.duration_since(now) {
                    Ok(until) => format!("in {}s", until.as_secs()),
                    Err(_) => "due".into(),
                },
                _ => "unknown".into(),
            };
            (format!("{state:?}"), wake)
        })
        .unwrap_or_else(|| ("unknown".into(), "unknown".into()));
    let last_action = activity
        .last_action
        .map(|(outcome, time)| {
            let age = now
                .duration_since(time)
                .ok()
                .map(|age| format!("{}s ago", age.as_secs()))
                .unwrap_or_else(|| "time unknown".into());
            format!("{outcome:?} · {age}")
        })
        .unwrap_or_else(|| "none reported".into());
    let wall = session
        .elapsed
        .map(|elapsed| format!("{:.1}s", elapsed.as_secs_f64()))
        .unwrap_or_else(|| "unknown".into());
    let quota = session
        .quota
        .map(|quota| format!("{quota:?}"))
        .unwrap_or_else(|| "unknown".into());
    let pending = match session.pending_user_action {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    };
    vec![
        Line::styled(
            state_label(session.state),
            state_style(session.state).add_modifier(Modifier::BOLD),
        ),
        Line::raw(format!(
            "Thread  {}",
            safe_label(&session.binding.thread_id.0)
        )),
        Line::raw(format!("Task    {task}")),
        Line::styled(
            format!("Last error    {error}"),
            Style::default().fg(if activity.last_error.is_some() {
                WARNING
            } else {
                MUTED
            }),
        ),
        Line::raw(format!("Recovery  {recovery}   Next wake  {wake}")),
        Line::raw(format!("Quota  {quota}   User action pending  {pending}")),
        Line::raw(format!("Last action  {last_action}")),
        Line::raw(format!(
            "Commands  {}   Tests  {}   Wall  {wall}",
            value(counters.commands),
            value(counters.tests)
        )),
        Line::raw(format!(
            "Tokens  fresh {}   cached {}   total {}",
            value(counters.fresh),
            value(counters.cached),
            value(counters.total)
        )),
    ]
}

fn state_label(state: AgentState) -> &'static str {
    match state {
        AgentState::Active => "Active",
        AgentState::Idle => "Idle",
        AgentState::Exited => "Exited",
        AgentState::Unknown => "Unknown",
    }
}

fn state_style(state: AgentState) -> Style {
    Style::default().fg(match state {
        AgentState::Active => ACCENT,
        AgentState::Idle => TEXT,
        AgentState::Exited | AgentState::Unknown => MUTED,
    })
}

fn value(value: Option<impl fmt::Display>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".into())
}
