//! Teoria musical mínima: nomes de notas, acordes, escalas, tonalidades e Camelot.
//!
//! Convenção MIDI: C4 = 60 (dó central), A4 = 69 = 440 Hz.

use std::fmt;

const SHARP_NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

/// Converte um número MIDI em nome ("A4", "C#3").
pub fn midi_to_name(midi: u8) -> String {
    let pc = (midi % 12) as usize;
    let octave = (midi as i32 / 12) - 1;
    format!("{}{}", SHARP_NAMES[pc], octave)
}

/// Frequência em Hz de uma nota MIDI (pode ser fracionária para glide/detune).
pub fn midi_to_hz(midi: f32) -> f32 {
    440.0 * 2f32.powf((midi - 69.0) / 12.0)
}

/// Lê uma classe de altura ("C", "C#", "Db", "bb" ...). Retorna (pitch class, bytes consumidos).
fn parse_pitch_class(s: &str) -> Option<(u8, usize)> {
    let mut chars = s.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    let base: i32 = match letter {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let mut used = 1;
    let mut acc = 0;
    for c in s[1..].chars() {
        match c {
            '#' | '♯' => acc += 1,
            'b' | '♭' => acc -= 1,
            _ => break,
        }
        used += c.len_utf8();
    }
    Some(((base + acc).rem_euclid(12) as u8, used))
}

/// Lê um nome de nota com oitava ("C3", "F#4", "Eb2", "c-1").
pub fn parse_note_name(s: &str) -> Option<u8> {
    let s = s.trim();
    let (pc, used) = parse_pitch_class(s)?;
    let rest = &s[used..];
    let octave: i32 = rest.parse().ok()?;
    let midi = (octave + 1) * 12 + pc as i32;
    (0..=127).contains(&midi).then_some(midi as u8)
}

/// Qualidade de tonalidade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Major,
    Minor,
}

/// Uma tonalidade (ex.: A minor).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub tonic: u8,
    pub mode: Mode,
}

impl Key {
    /// Aceita "A minor", "Am", "A min", "F# major", "Fsharp maj", "C", "8A" (Camelot).
    pub fn parse(s: &str) -> Option<Key> {
        let t = s.trim();
        if let Some(k) = Key::from_camelot(t) {
            return Some(k);
        }
        let (tonic, used) = parse_pitch_class(t)?;
        let rest = t[used..].trim().to_lowercase();
        let mode = match rest.as_str() {
            "" | "maj" | "major" | "maior" | "M" => Mode::Major,
            "m" | "min" | "minor" | "menor" => Mode::Minor,
            _ => return None,
        };
        Some(Key { tonic, mode })
    }

    /// Notação Camelot (usada por DJs para mixagem harmônica): 1A..12A menores, 1B..12B maiores.
    pub fn camelot(&self) -> String {
        // Posição no círculo de quintas: C maj = 8B, A min = 8A.
        let fifths = (self.tonic as i32 * 7).rem_euclid(12); // C=0, G=1, D=2 ...
        match self.mode {
            Mode::Major => format!("{}B", (fifths + 7).rem_euclid(12) + 1),
            Mode::Minor => {
                // relativa maior está 3 semitons acima
                let rel = ((self.tonic as i32 + 3).rem_euclid(12) * 7).rem_euclid(12);
                format!("{}A", (rel + 7).rem_euclid(12) + 1)
            }
        }
    }

    pub fn from_camelot(s: &str) -> Option<Key> {
        let s = s.trim().to_uppercase();
        let (num, letter) = s.split_at(s.len().checked_sub(1)?);
        let n: i32 = num.parse().ok()?;
        if !(1..=12).contains(&n) {
            return None;
        }
        let fifths = (n - 1 - 7).rem_euclid(12);
        // inverso de pc*7 mod 12 é pc*7 mod 12 (7*7=49≡1)
        let major_tonic = (fifths * 7).rem_euclid(12) as u8;
        match letter {
            "B" => Some(Key { tonic: major_tonic, mode: Mode::Major }),
            "A" => Some(Key { tonic: (major_tonic + 9) % 12, mode: Mode::Minor }),
            _ => None,
        }
    }

    /// Relativa maior/menor (mesmas notas; mesmo número no Camelot).
    pub fn relative(&self) -> Key {
        match self.mode {
            Mode::Major => Key { tonic: (self.tonic + 9) % 12, mode: Mode::Minor },
            Mode::Minor => Key { tonic: (self.tonic + 3) % 12, mode: Mode::Major },
        }
    }

    /// Intervalos da escala (maior natural / menor natural).
    pub fn scale_intervals(&self) -> [u8; 7] {
        match self.mode {
            Mode::Major => [0, 2, 4, 5, 7, 9, 11],
            Mode::Minor => [0, 2, 3, 5, 7, 8, 10],
        }
    }

    /// Classes de altura da escala.
    pub fn scale_pitch_classes(&self) -> Vec<u8> {
        self.scale_intervals().iter().map(|i| (self.tonic + i) % 12).collect()
    }

    /// Acordes diatônicos em tríades (I..vii), como símbolos ("Am", "C", "Bdim").
    pub fn diatonic_triads(&self) -> Vec<String> {
        let pcs = self.scale_pitch_classes();
        (0..7)
            .map(|d| {
                let root = pcs[d];
                let third = pcs[(d + 2) % 7];
                let fifth = pcs[(d + 4) % 7];
                let i3 = (third + 12 - root) % 12;
                let i5 = (fifth + 12 - root) % 12;
                let q = match (i3, i5) {
                    (4, 7) => "",
                    (3, 7) => "m",
                    (3, 6) => "dim",
                    _ => "",
                };
                format!("{}{}", SHARP_NAMES[root as usize], q)
            })
            .collect()
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let m = match self.mode {
            Mode::Major => "major",
            Mode::Minor => "minor",
        };
        write!(f, "{} {}", SHARP_NAMES[self.tonic as usize], m)
    }
}

/// Acorde interpretado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chord {
    pub root: u8,
    /// Intervalos em semitons a partir da fundamental (inclui 0).
    pub intervals: Vec<u8>,
    /// Baixo alternativo (acorde com barra, ex.: C/E).
    pub bass: Option<u8>,
}

impl Chord {
    /// Interpreta símbolos como "Am", "F#m7", "Cmaj7", "G7", "Dsus4", "Bdim", "Eaug", "Cadd9", "Am/E", "N.C." não é suportado.
    pub fn parse(symbol: &str) -> Option<Chord> {
        let s = symbol.trim();
        let (main, bass) = match s.split_once('/') {
            Some((m, b)) => (m, Some(parse_pitch_class(b.trim()).filter(|(_, u)| *u == b.trim().len())?.0)),
            None => (s, None),
        };
        let (root, used) = parse_pitch_class(main)?;
        let q = &main[used..];
        let intervals: Vec<u8> = match q {
            "" | "maj" | "M" => vec![0, 4, 7],
            "m" | "min" | "-" => vec![0, 3, 7],
            "5" => vec![0, 7],
            "dim" | "o" => vec![0, 3, 6],
            "aug" | "+" => vec![0, 4, 8],
            "sus2" => vec![0, 2, 7],
            "sus4" | "sus" => vec![0, 5, 7],
            "6" => vec![0, 4, 7, 9],
            "m6" => vec![0, 3, 7, 9],
            "7" => vec![0, 4, 7, 10],
            "maj7" | "M7" => vec![0, 4, 7, 11],
            "m7" | "min7" | "-7" => vec![0, 3, 7, 10],
            "m7b5" | "ø" => vec![0, 3, 6, 10],
            "dim7" | "o7" => vec![0, 3, 6, 9],
            "mmaj7" | "mM7" => vec![0, 3, 7, 11],
            "add9" => vec![0, 4, 7, 14],
            "madd9" => vec![0, 3, 7, 14],
            "9" => vec![0, 4, 7, 10, 14],
            "maj9" | "M9" => vec![0, 4, 7, 11, 14],
            "m9" => vec![0, 3, 7, 10, 14],
            "11" => vec![0, 4, 7, 10, 14, 17],
            "m11" => vec![0, 3, 7, 10, 14, 17],
            _ => return None,
        };
        Some(Chord { root, intervals, bass })
    }

    /// Voicing em posição fundamental começando na oitava pedida (oitava 4 => fundamental entre C4 e B4).
    pub fn root_position(&self, octave: i32) -> Vec<u8> {
        let base = (octave + 1) * 12 + self.root as i32;
        self.intervals
            .iter()
            .map(|i| (base + *i as i32).clamp(0, 127) as u8)
            .collect()
    }

    /// Escolhe a inversão cujo centro fica mais próximo de `target_center` (condução de vozes simples).
    pub fn voiced_near(&self, target_center: f32) -> Vec<u8> {
        let mut best: Option<(f32, Vec<u8>)> = None;
        for octave in 1..=6 {
            let mut notes = self.root_position(octave);
            for _inv in 0..notes.len() {
                let center = notes.iter().map(|&n| n as f32).sum::<f32>() / notes.len() as f32;
                let d = (center - target_center).abs();
                if best.as_ref().is_none_or(|(bd, _)| d < *bd) {
                    best = Some((d, notes.clone()));
                }
                // próxima inversão: sobe a nota mais grave uma oitava
                notes.sort_unstable();
                let low = notes.remove(0);
                notes.push(low.saturating_add(12).min(127));
            }
        }
        let mut v = best.map(|(_, v)| v).unwrap_or_default();
        v.sort_unstable();
        v
    }

    /// Nota de baixo (fundamental ou baixo da barra) na oitava pedida.
    pub fn bass_note(&self, octave: i32) -> u8 {
        let pc = self.bass.unwrap_or(self.root) as i32;
        ((octave + 1) * 12 + pc).clamp(0, 127) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_names() {
        assert_eq!(parse_note_name("C4"), Some(60));
        assert_eq!(parse_note_name("A4"), Some(69));
        assert_eq!(parse_note_name("Eb2"), Some(39));
        assert_eq!(parse_note_name("F#-1"), Some(6));
        assert_eq!(parse_note_name("H2"), None);
        assert_eq!(midi_to_name(61), "C#4");
        assert!((midi_to_hz(69.0) - 440.0).abs() < 1e-3);
    }

    #[test]
    fn chords() {
        let am = Chord::parse("Am").unwrap();
        assert_eq!(am.root_position(3), vec![57, 60, 64]);
        let c7 = Chord::parse("Cmaj7").unwrap();
        assert_eq!(c7.intervals, vec![0, 4, 7, 11]);
        let slash = Chord::parse("C/E").unwrap();
        assert_eq!(slash.bass_note(2), 40);
        assert!(Chord::parse("Xm").is_none());
        let v = Chord::parse("F").unwrap().voiced_near(62.0);
        let center = v.iter().map(|&n| n as f32).sum::<f32>() / v.len() as f32;
        assert!((center - 62.0).abs() <= 4.0, "{v:?}");
    }

    #[test]
    fn keys_and_camelot() {
        let am = Key::parse("A minor").unwrap();
        assert_eq!(am.camelot(), "8A");
        assert_eq!(Key::parse("C").unwrap().camelot(), "8B");
        assert_eq!(Key::parse("G major").unwrap().camelot(), "9B");
        assert_eq!(Key::parse("E minor").unwrap().camelot(), "9A");
        assert_eq!(Key::parse("F# minor").unwrap().camelot(), "11A");
        for n in 1..=12 {
            for l in ["A", "B"] {
                let code = format!("{n}{l}");
                assert_eq!(Key::from_camelot(&code).unwrap().camelot(), code);
            }
        }
        assert_eq!(Key::parse("Am").unwrap().diatonic_triads()[0], "Am");
        assert_eq!(Key::parse("C").unwrap().relative().to_string(), "A minor");
        assert_eq!(Key::parse("E minor").unwrap().relative().to_string(), "G major");
        assert_eq!(Key::parse("C major").unwrap().diatonic_triads(), vec!["C", "Dm", "Em", "F", "G", "Am", "Bdim"]);
    }
}
