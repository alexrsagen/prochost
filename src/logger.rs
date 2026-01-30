use fmt::Write;
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};

use env_logger::Builder;
use env_logger::fmt::style::Style;
use log::{LevelFilter, SetLoggerError};

use crate::GLOBAL;

static TARGET_FORMATTER: PaddingFormatter = PaddingFormatter::new();

pub fn try_init(level_filter: LevelFilter) -> Result<(), SetLoggerError> {
    let mut builder = Builder::new();

    builder.filter_level(level_filter);

    builder.format(|f, record| {
        use std::io::Write;

        let target = record.target();
        let target_padded = TARGET_FORMATTER.pad(target);

        let mem = GLOBAL.get_bytesize();

        let args = record.args();

        let level = record.level();

        let time = f.timestamp_millis();

        let level_style = f.default_level_style(level);
        let target_style = Style::new().bold();

        writeln!(f, "[{time}][{level_style}{level:<5}{level_style:#}][{target_style}{target_padded}{target_style:#}][MEM:{mem:>10}] {args}")
    });

    builder.try_init()?;
    Ok(())
}

struct Padded<'a, T> {
    value: T,
    formatter: &'a PaddingFormatter,
}

impl<'a, T: fmt::Display> fmt::Display for Padded<'a, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let max_width = self.formatter.max_width.load(Ordering::Relaxed);

        let mut tw = TrackingWriter {
            writer: f,
            written_chars: 0,
        };
        write!(tw, "{: <max_width$}", self.value)?;
        let width = tw.written_chars;

        if width > max_width {
            self.formatter.max_width.store(width, Ordering::Relaxed);
        }
        Ok(())
    }
}

struct PaddingFormatter {
    max_width: AtomicUsize,
}

impl PaddingFormatter {
    const fn new() -> Self {
        Self {
            max_width: AtomicUsize::new(0),
        }
    }

    fn pad<'a, T: fmt::Display>(&'a self, value: T) -> Padded<'a, T> {
        Padded {
            value,
            formatter: self,
        }
    }
}

struct TrackingWriter<W> {
    writer: W,
    written_chars: usize,
}

impl<W: fmt::Write> fmt::Write for TrackingWriter<W> {
    fn write_char(&mut self, c: char) -> fmt::Result {
        self.writer.write_char(c)?;
        self.written_chars += 1;
        Ok(())
    }

    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.writer.write_str(s)?;
        self.written_chars += s.chars().count();
        Ok(())
    }
}
