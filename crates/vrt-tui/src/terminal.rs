use std::io;

use ratatui::{Frame, Terminal, backend::Backend, layout::Rect};

/// A resize notification invalidates the host's cells even if the window
/// has returned to the previous size by the time we query it.
pub(crate) struct Screen<B: Backend> {
    terminal: Terminal<B>,
    area: Option<Rect>,
    invalidated: bool,
    synchronize: fn(&mut B, bool) -> io::Result<()>,
}

impl<B: Backend> Screen<B> {
    pub(crate) fn new(terminal: Terminal<B>) -> Self {
        Self {
            terminal,
            area: None,
            invalidated: true,
            synchronize: |_, _| Ok(()),
        }
    }

    pub(crate) fn with_synchronization(
        mut self,
        synchronize: fn(&mut B, bool) -> io::Result<()>,
    ) -> Self {
        self.synchronize = synchronize;
        self
    }

    pub(crate) fn invalidate(&mut self) {
        self.invalidated = true;
    }

    pub(crate) fn geometry_matches(&mut self) -> io::Result<bool> {
        let matches = !self.invalidated && self.area == Some(self.actual_area()?);
        self.invalidated |= !matches;
        Ok(matches)
    }

    fn actual_area(&self) -> io::Result<Rect> {
        let size = self.terminal.size()?;
        Ok(Rect::new(0, 0, size.width, size.height))
    }

    pub(crate) fn paint<T>(
        &mut self,
        dirty: bool,
        render: impl FnOnce(&mut Frame<'_>) -> T,
    ) -> io::Result<Option<(T, bool)>> {
        let area = self.actual_area()?;
        if area.is_empty() {
            self.invalidate();
            return Ok(None);
        }
        let previous_area = self.area;
        let rebuilt = self.invalidated || previous_area != Some(area);
        if !rebuilt && !dirty {
            return Ok(None);
        }
        if rebuilt {
            (self.synchronize)(self.terminal.backend_mut(), true)?;
        }
        let result = (|| -> io::Result<_> {
            if rebuilt {
                // Resize updates both Ratatui buffers and clears the physical viewport.
                // It also works when the dimensions match but the contents no longer do.
                self.terminal.resize(area)?;
            }
            let mut result = None;
            let frame = self.terminal.draw(|frame| result = Some(render(frame)))?;
            self.area = Some(frame.area);
            Ok(result.map(|result| (result, rebuilt || previous_area != self.area)))
        })();
        let end = if rebuilt {
            (self.synchronize)(self.terminal.backend_mut(), false)
        } else {
            Ok(())
        };
        let result = result?;
        end?;
        self.invalidated = self.area != Some(self.actual_area()?);
        Ok(result)
    }

    pub(crate) fn into_terminal(self) -> Terminal<B> {
        self.terminal
    }

    #[cfg(test)]
    pub(crate) fn terminal_mut(&mut self) -> &mut Terminal<B> {
        &mut self.terminal
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{backend::TestBackend, widgets::Paragraph};

    #[test]
    fn resize_returning_to_the_same_size_requires_host_invalidation() {
        let draw = |frame: &mut Frame<'_>| {
            let area = frame.area();
            frame.render_widget(
                Paragraph::new("Aligned footer"),
                Rect::new(0, area.bottom() - 1, area.width, 1),
            );
        };
        let mut screen = Screen::new(Terminal::new(TestBackend::new(60, 20)).unwrap());
        screen.paint(true, draw).unwrap();
        let expected = screen.terminal_mut().backend().buffer().clone();
        let backend = screen.terminal_mut().backend_mut();
        backend.resize(40, 15);
        backend.resize(60, 20);
        // Ratatui's existing autoresize sees the same size and diffs against
        // the stale previous frame. It cannot recover the changed host cells.
        screen.terminal_mut().draw(draw).unwrap();
        assert_ne!(screen.terminal_mut().backend().buffer(), &expected);
        screen.invalidate();
        assert!(!screen.geometry_matches().unwrap());
        assert!(screen.paint(false, draw).unwrap().is_some());
        assert_eq!(screen.terminal_mut().backend().buffer(), &expected);
        assert!(screen.geometry_matches().unwrap());
        assert!(screen.paint(false, draw).unwrap().is_none());
    }
}
