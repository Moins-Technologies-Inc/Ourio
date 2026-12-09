//! Responsive 2-pane `ratatui` renderer for `ourio settings tui`
//! (Moins-Technologies-Inc/Ourio#116).

use ourio_host::ourio_settings_adapter::{
    descriptor_for, is_forbidden_file_setting, redact_personal_paths, ApplyScope,
    SecurityImpact, SettingEditOp, ValueType,
};
use ourio_host::settings_panel::{PanelInputMode, SettingsPanelState, SECTIONS};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Clear, List, ListItem, ListState, Paragraph, Tabs, Wrap,
};
use ratatui::Frame;

/// Terminal width threshold (in columns) for switching between side-by-side
/// 2-pane (`Wide`) and vertically stacked (`Narrow`) layouts.
pub(crate) const WIDE_LAYOUT_MIN_COLS: u16 = 90;

/// Responsive layout mode chosen from the terminal width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TuiLayoutKind {
    /// Side-by-side 2-pane split (`width >= 90` columns).
    Wide,
    /// Vertically stacked split (`width < 90` columns, usable at `80x24`).
    Narrow,
}

/// Choose [`TuiLayoutKind`] based on terminal column width.
#[must_use]
pub(crate) const fn layout_kind(width: u16) -> TuiLayoutKind {
    if width >= WIDE_LAYOUT_MIN_COLS {
        TuiLayoutKind::Wide
    } else {
        TuiLayoutKind::Narrow
    }
}

/// Render the full Ourio live settings TUI frame.
pub(crate) fn render(
    frame: &mut Frame,
    panel: &mut SettingsPanelState,
    tui_notice: Option<&str>,
) {
    let area = frame.area();
    let has_banner = banner_content(panel, tui_notice).is_some();
    let banner_height = if has_banner { 1 } else { 0 };

    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(8),
            Constraint::Length(banner_height),
            Constraint::Length(1),
        ])
        .split(area);

    render_header(frame, outer[0], panel);

    let (list_pane, detail_pane) = match layout_kind(area.width) {
        TuiLayoutKind::Wide => {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
                .split(outer[1]);
            (cols[0], cols[1])
        }
        TuiLayoutKind::Narrow => {
            let rows = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Percentage(52), Constraint::Percentage(48)])
                .split(outer[1]);
            (rows[0], rows[1])
        }
    };

    render_left_pane(frame, list_pane, panel);
    render_detail_pane(frame, detail_pane, panel);

    if let Some((style, text)) = banner_content(panel, tui_notice) {
        frame.render_widget(Paragraph::new(text).style(style), outer[2]);
    }

    render_footer(frame, outer[3]);

    if panel.mode() == PanelInputMode::ConfirmElevated {
        render_confirm_modal(frame, area, panel);
    }
}

fn render_header(frame: &mut Frame, area: Rect, panel: &SettingsPanelState) {
    let staged_count = panel.staged_ops().len();
    let mode_label = match panel.mode() {
        PanelInputMode::Browse => "BROWSE",
        PanelInputMode::FilterInput => "FILTER",
        PanelInputMode::InlineValueEdit => "EDIT",
        PanelInputMode::ConfirmElevated => "CONFIRM",
    };
    let text = if staged_count > 0 {
        format!(" Ourio Settings  [{mode_label}]  ({staged_count} staged)")
    } else {
        format!(" Ourio Settings  [{mode_label}]")
    };
    let header = Paragraph::new(text).style(
        Style::default()
            .fg(Color::White)
            .bg(Color::Rgb(28, 52, 92))
            .add_modifier(Modifier::BOLD),
    );
    frame.render_widget(header, area);
}

fn render_left_pane(frame: &mut Frame, area: Rect, panel: &mut SettingsPanelState) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Length(1),
            Constraint::Min(4),
        ])
        .split(area);

    // 8 section tabs
    let titles: Vec<Line> = SECTIONS.iter().map(|s| Line::from(s.label)).collect();
    let selected_tab = if panel.filter_query().is_empty() {
        Some(panel.active_section_index())
    } else {
        None
    };
    let tabs = Tabs::new(titles)
        .select(selected_tab)
        .block(Block::default().borders(Borders::BOTTOM))
        .style(Style::default().fg(Color::Gray))
        .highlight_style(
            Style::default()
                .fg(Color::LightCyan)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
        );
    frame.render_widget(tabs, chunks[0]);

    // Filter bar
    let (filter_text, filter_style) = if panel.mode() == PanelInputMode::FilterInput {
        (
            format!(" Filter: {}_", panel.filter_query()),
            Style::default()
                .fg(Color::LightCyan)
                .add_modifier(Modifier::BOLD),
        )
    } else if !panel.filter_query().is_empty() {
        (
            format!(" Filter: {}  ('/' edit)", panel.filter_query()),
            Style::default().fg(Color::Yellow),
        )
    } else {
        (
            " Press '/' to filter all 52 settings...".to_owned(),
            Style::default().fg(Color::DarkGray),
        )
    };
    frame.render_widget(Paragraph::new(filter_text).style(filter_style), chunks[1]);

    // Scrollable settings list
    let list_inner_h = chunks[2].height.saturating_sub(2) as usize;
    panel.ensure_selection_visible(list_inner_h.max(1));

    let rows = panel.visible_rows();
    let items: Vec<ListItem> = rows
        .iter()
        .map(|row| {
            let dirty_mark = if row.is_dirty { "* " } else { "  " };
            let value_text = if panel.mode() == PanelInputMode::InlineValueEdit
                && panel.inline_key() == Some(row.key.as_str())
            {
                format!("[{}_]", panel.inline_buffer())
            } else {
                row.display_value.clone()
            };
            let scope_tag = match row.apply_scope {
                ApplyScope::Live => "Live",
                ApplyScope::NextWindow => "NextWin",
                ApplyScope::NextSession => "NextSes",
            };
            let sec_tag = if row.is_read_only {
                " [RO]"
            } else if row.security_impact == SecurityImpact::Elevated {
                " [ELEV]"
            } else {
                ""
            };
            let line = Line::from(vec![
                Span::styled(
                    dirty_mark,
                    if row.is_dirty {
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default()
                    },
                ),
                Span::raw(format!("{} = {value_text} ", row.short_key)),
                Span::styled(
                    format!("[{scope_tag}]{sec_tag}"),
                    Style::default().fg(Color::Yellow),
                ),
            ]);
            ListItem::new(line)
        })
        .collect();

    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" Settings ({}) ", rows.len())),
        )
        .highlight_style(
            Style::default()
                .bg(Color::Rgb(42, 72, 120))
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        );

    let mut list_state = ListState::default()
        .with_offset(panel.scroll_offset())
        .with_selected(if rows.is_empty() {
            None
        } else {
            Some(panel.selected_row_index())
        });
    frame.render_stateful_widget(list, chunks[2], &mut list_state);
}

fn render_detail_pane(frame: &mut Frame, area: Rect, panel: &SettingsPanelState) {
    let show_staged_box = area.height >= 12;
    let (detail_area, staged_area) = if show_staged_box {
        let staged_h = (panel.staged_ops().len() as u16 + 2).clamp(4, 8);
        let splits = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(6), Constraint::Length(staged_h)])
            .split(area);
        (splits[0], Some(splits[1]))
    } else {
        (area, None)
    };

    let detail_lines = if let Some(detail) = panel.selected_detail() {
        let mut lines = vec![
            Line::from(Span::styled(
                detail.full_key,
                Style::default()
                    .fg(Color::LightCyan)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(detail.description),
            Line::from(""),
            Line::from(vec![
                Span::styled("Current: ", Style::default().fg(Color::Gray)),
                Span::styled(
                    detail.current_value,
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                ),
            ]),
            Line::from(vec![
                Span::styled("Default: ", Style::default().fg(Color::Gray)),
                Span::raw(detail.default_value),
            ]),
            Line::from(vec![
                Span::styled("Allowed: ", Style::default().fg(Color::Gray)),
                Span::raw(detail.allowed_values),
            ]),
            Line::from(vec![
                Span::styled("Scope:   ", Style::default().fg(Color::Gray)),
                Span::styled(detail.apply_scope_text, Style::default().fg(Color::Green)),
            ]),
        ];
        if let Some(note) = detail.security_note {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                format!("! {note}"),
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            )));
        }
        if let Some(staged) = detail.staged_summary {
            lines.push(Line::from(Span::styled(
                format!("Pending: {staged}"),
                Style::default().fg(Color::Cyan),
            )));
        }
        lines
    } else {
        vec![Line::from(Span::styled(
            "No settings match the current filter.",
            Style::default().fg(Color::DarkGray),
        ))]
    };

    let detail_widget = Paragraph::new(detail_lines)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Setting Details "),
        )
        .wrap(Wrap { trim: true });
    frame.render_widget(detail_widget, detail_area);

    if let Some(s_area) = staged_area {
        let staged_ops = panel.staged_ops();
        let staged_lines: Vec<Line> = if staged_ops.is_empty() {
            vec![Line::from(Span::styled(
                "No unsaved changes.",
                Style::default().fg(Color::DarkGray),
            ))]
        } else {
            staged_ops
                .iter()
                .map(|(key, op)| {
                    let short = key.strip_prefix("terminal.ourio.").unwrap_or(key);
                    let summary = match op {
                        SettingEditOp::Set { raw_value, .. } => {
                            let desc = descriptor_for(key);
                            if desc.as_ref().is_some_and(|d| d.sensitive)
                                || is_forbidden_file_setting(key)
                            {
                                format!("set {short} = <redacted>")
                            } else if desc.as_ref().is_some_and(|d| {
                                matches!(d.value_type, ValueType::StringList)
                            }) && raw_value.is_empty()
                            {
                                format!("set {short} = []")
                            } else {
                                format!(
                                    "set {short} = {}",
                                    redact_personal_paths(raw_value)
                                )
                            }
                        }
                        SettingEditOp::Unset { .. } => {
                            format!("unset {short} (revert to default)")
                        }
                    };
                    Line::from(Span::styled(summary, Style::default().fg(Color::Cyan)))
                })
                .collect()
        };
        let staged_widget = Paragraph::new(staged_lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(format!(" Staged Changes ({}) ", staged_ops.len())),
            )
            .wrap(Wrap { trim: true });
        frame.render_widget(staged_widget, s_area);
    }
}

fn render_confirm_modal(frame: &mut Frame, area: Rect, panel: &SettingsPanelState) {
    let Some(prompt) = panel.pending_confirm() else {
        return;
    };
    let modal_area = centered_rect(72, 50, area);
    frame.render_widget(Clear, modal_area);

    let mut lines = vec![
        Line::from(Span::styled(
            "Elevated security settings or security notices require confirmation:",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
    ];
    if !prompt.keys.is_empty() {
        lines.push(Line::from(format!(
            "Elevated keys: {}",
            prompt.keys.join(", ")
        )));
    }
    for notice in &prompt.notices {
        lines.push(Line::from(format!(
            "Notice [{}] {}: {}",
            notice.code,
            notice.key,
            redact_personal_paths(&notice.message)
        )));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Press [y] or [Enter] to save, [n] or [Esc] to cancel.",
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    )));

    let modal = Paragraph::new(lines)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Yellow))
                .title(" Confirm Elevated Security Settings Change "),
        )
        .wrap(Wrap { trim: true });
    frame.render_widget(modal, modal_area);
}

fn banner_content<'a>(
    panel: &'a SettingsPanelState,
    tui_notice: Option<&'a str>,
) -> Option<(Style, &'a str)> {
    if let Some(err) = panel.error_message() {
        return Some((
            Style::default()
                .fg(Color::White)
                .bg(Color::Rgb(110, 30, 35)),
            err,
        ));
    }
    if let Some(ext) = panel.external_change_banner() {
        return Some((
            Style::default().fg(Color::White).bg(Color::Rgb(95, 62, 20)),
            ext,
        ));
    }
    if let Some(notice) = tui_notice {
        return Some((
            Style::default().fg(Color::White).bg(Color::Rgb(28, 72, 95)),
            notice,
        ));
    }
    panel.status_message().map(|msg| {
        (
            Style::default().fg(Color::White).bg(Color::Rgb(28, 82, 52)),
            msg,
        )
    })
}

fn render_footer(frame: &mut Frame, area: Rect) {
    let text = " Tab/Shift+Tab:Section  ↑/↓/j/k:Move  Enter/Space:Edit  /:Filter  r:Reset  Ctrl+S:Save  q/Esc:Quit";
    frame.render_widget(
        Paragraph::new(text).style(Style::default().fg(Color::Gray)),
        area,
    );
}

fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1])[1]
}
