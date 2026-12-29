//! `style:num-format` names of the numbering sequences beyond `1`, `a`, `A`, `i` and `I`. The
//! schema (ODF 1.3 §19.500) allows any string; LibreOffice names a sequence by how it starts.

use craft_wordmodel::section::NumFormat as F;

/// Where several formats share a name, the first is the one read. ODF has no name for the others,
/// which number alike to 10 at least and part later: `ChineseCounting` at 100 (一〇〇, not 一百),
/// `JapaneseDigitalTenThousand` at 10,000, `DecimalEnclosedCircleChinese` at 11.
const SEQUENCES: &[(&str, &[F])] = &[
    ("01, 02, 03, ...", &[F::DecimalZero]),
    ("1st", &[F::Ordinal]),
    ("One", &[F::CardinalText]),
    ("First", &[F::OrdinalText]),
    ("*, †, ‡, §, **, ††, ...", &[F::Chicago]),
    ("①, ②, ③, ...", &[F::DecimalEnclosedCircle, F::DecimalEnclosedCircleChinese]),
    // Named as the others are; a reader that doesn't know it shows 1, 2, 3.
    ("㊀, ㊁, ㊂, ...", &[F::IdeographEnclosedCircle]),
    ("一, 二, 三, ...", &[F::ChineseCountingThousand, F::ChineseCounting, F::TaiwaneseCountingThousand, F::TaiwaneseCounting, F::JapaneseCounting]),
    // Digit by digit: 11 is 一一, not 十一.
    ("一, 二, 三, ... (ko)", &[F::KoreanDigital2, F::IdeographDigital, F::TaiwaneseDigital, F::JapaneseDigitalTenThousand]),
    ("壹, 贰, 叁, ...", &[F::ChineseLegalSimplified]),
    ("壹, 貳, 參, ...", &[F::IdeographLegalTraditional]),
    ("壱, 弐, 参, ...", &[F::JapaneseLegal]),
    ("甲, 乙, 丙, ...", &[F::IdeographTraditional]),
    ("子, 丑, 寅, ...", &[F::IdeographZodiac]),
    ("ア, イ, ウ, ...", &[F::AiueoFullWidth]),
    ("ｱ, ｲ, ｳ, ...", &[F::Aiueo]),
    ("イ, ロ, ハ, ...", &[F::IrohaFullWidth]),
    ("ｲ, ﾛ, ﾊ, ...", &[F::Iroha]),
    ("가, 나, 다, ...", &[F::Ganada]),
    ("ㄱ, ㄴ, ㄷ, ...", &[F::Chosung]),
    ("일, 이, 삼, ...", &[F::KoreanCounting]),
    ("일, 이, 삼, ... (ko-x-digital)", &[F::KoreanDigital]),
    ("하나, 둘, 셋, ...", &[F::KoreanLegal]),
    ("а, б, .., аа, бб, ... (ru)", &[F::RussianLower]),
    ("А, Б, .., Аа, Бб, ... (ru)", &[F::RussianUpper]),
    // As LibreOffice saves Word's Russian lists; after the last letter it goes on otherwise.
    ("а, б, .., аа, аб, ... (ru)", &[F::RussianLower]),
    ("А, Б, .., Аа, Аб, ... (ru)", &[F::RussianUpper]),
    ("א, י, ק, ...", &[F::Hebrew1]),
    ("א, ב, ג, ...", &[F::Hebrew2]),
    ("أ, ب, ت, ...", &[F::ArabicAlpha]),
    ("ا, ب, ج, ...", &[F::ArabicAbjad]),
    ("क, ख, ग, ...", &[F::HindiVowels]),
    ("ก, ข, ค, ...", &[F::ThaiLetters]),
];

pub(super) fn from_name(name: &str) -> Option<F> {
    SEQUENCES.iter().find(|(n, _)| *n == name).and_then(|(_, f)| f.first().copied())
}

pub(super) fn name(f: F) -> Option<&'static str> {
    SEQUENCES.iter().find(|(_, all)| all.contains(&f)).map(|(n, _)| *n)
}
