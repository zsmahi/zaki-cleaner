//! Résumés par règle, au-delà de `LISTED` fichiers : plan, compte rendu, avancement.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::time::{Duration, Instant};

use zaki_domain::RuleId;

use crate::render::{disk_space, format_size};

/// Jusqu'à ce nombre, chaque fichier est affiché ; au-delà, un résumé par règle.
pub const LISTED: usize = 50;
/// Entre deux lignes d'avancement.
pub const PROGRESS_EVERY: Duration = Duration::from_secs(5);

/// « 9 012 fichiers ».
pub fn files(count: usize) -> String {
    let digits = count.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(' ');
        }
        text.push(digit);
    }
    format!("{text} fichier{}", if count > 1 { "s" } else { "" })
}

/// Taille de tous les fichiers, et place de ceux qui n'ont pas d'autre lien physique.
#[derive(Debug, Clone, Copy, Default)]
pub struct Tally {
    pub count: usize,
    pub size: u64,
    pub space: u64,
    /// Une place n'a pas pu être lue : `space` est un minimum.
    pub at_least: bool,
    /// Fichiers qui ont un autre lien physique : leur contenu restera.
    pub linked: usize,
}

impl Tally {
    pub fn add(&mut self, size: u64, links: Option<u64>, allocated: Option<u64>) {
        self.count += 1;
        self.size = self.size.saturating_add(size);
        match (links, allocated) {
            (Some(2..), _) => self.linked += 1,
            (_, Some(allocated)) => self.space = self.space.saturating_add(allocated),
            (_, None) => self.at_least = true,
        }
    }

    /// « 9 012 fichiers, taille 2,0 Gio, place sur le disque 2,0 Gio ».
    pub fn line(&self) -> String {
        format!(
            "{}, taille {}, {}",
            files(self.count),
            format_size(self.size),
            disk_space(self.space, self.at_least)
        )
    }

    pub fn linked_line(&self) -> String {
        if self.linked == 0 {
            return String::new();
        }
        format!(
            "Dont {} avec un autre lien physique, qui garde le contenu.\n",
            files(self.linked)
        )
    }
}

impl std::ops::AddAssign for Tally {
    fn add_assign(&mut self, other: Self) {
        self.count += other.count;
        self.size = self.size.saturating_add(other.size);
        self.space = self.space.saturating_add(other.space);
        self.at_least |= other.at_least;
        self.linked += other.linked;
    }
}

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
    fn counts_are_grouped_by_thousands() {
        for (count, text) in [
            (0, "0 fichier"),
            (1, "1 fichier"),
            (999, "999 fichiers"),
            (9_053, "9 053 fichiers"),
            (1_234_567, "1 234 567 fichiers"),
        ] {
            assert_eq!(files(count), text);
        }
    }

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
