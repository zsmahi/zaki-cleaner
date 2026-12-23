//! Résumés par règle, au-delà de `LISTED` fichiers : plan, compte rendu, avancement.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::time::{Duration, Instant};

use zaki_domain::RuleId;

pub use zaki_application::text::{Tally, files};

/// Jusqu'à ce nombre, chaque fichier est affiché ; au-delà, un résumé par règle.
pub const LISTED: usize = 50;
/// Entre deux lignes d'avancement.
pub const PROGRESS_EVERY: Duration = Duration::from_secs(5);

/// Une ligne de compte rendu.
pub struct Line {
    pub rule: RuleId,
    /// La ligne entière, sans retrait.
    pub text: String,
    /// Libellé sous lequel elle peut être comptée par règle ; `None` : échec,
    /// introuvable ou substitut, toujours affiché en entier.
    pub counted: Option<String>,
}

/// Jusqu'à `LISTED` lignes, toutes ; au-delà, celles qui se comptent sont comptées.
pub fn report(lines: &[Line]) -> String {
    let mut counts: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    let mut listed = String::new();
    for line in lines {
        match &line.counted {
            Some(label) if lines.len() > LISTED => {
                *counts.entry((&line.rule.0, label)).or_default() += 1;
            }
            _ => {
                let _ = writeln!(listed, "  {}", line.text);
            }
        }
    }
    let mut text = String::new();
    for ((rule, label), count) in counts {
        let _ = writeln!(text, "  {rule} : {}, {label}", files(count));
    }
    text + &listed
}

/// Une ligne d'avancement par période, au plus. Si elle ne peut pas être écrite, la
/// commande continue.
pub fn progress(
    output: &mut dyn std::io::Write,
    every: Duration,
) -> impl FnMut(usize, usize) + use<'_> {
    let mut last = Instant::now();
    move |done, total| {
        if done < total && last.elapsed() >= every {
            last = Instant::now();
            let line = format!("  {done} sur {} traités…\n", files(total));
            let _ = output
                .write_all(line.as_bytes())
                .and_then(|()| output.flush());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_written_once_per_period() {
        let mut output = Vec::new();
        let mut step = progress(&mut output, Duration::ZERO);
        step(1, 2);
        step(2, 2);
        drop(step);
        // Rien pour le dernier : le compte rendu suit.
        let text = String::from_utf8(output).unwrap();
        assert_eq!(text, "  1 sur 2 fichiers traités…\n");

        let mut output = Vec::new();
        let mut step = progress(&mut output, Duration::from_secs(3600));
        step(1, 2);
        drop(step);
        assert!(output.is_empty());
    }
}
