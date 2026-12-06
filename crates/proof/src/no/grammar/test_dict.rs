//! A tiny synthetic Norwegian Hunspell dictionary for the særskriving tests, written for these
//! tests (not taken from any real dictionary). It compounds by flag (`Z`), so it accepts
//! `fotsekk` by compounding while listing only some compounds itself (`fotball`, `datamaskin`,
//! `barnehage`, `stormann`, `fritid`, `lesebok`, `engang`), and a few verb forms for the `å`/`og`
//! tests.

use crate::affix::AffixDict;

const AFF: &str = "SET UTF-8
TRY eranstldgikmopbvfhjuøåæy
COMPOUNDFLAG Z
COMPOUNDMIN 3
SFX A Y 3
SFX A 0 en .
SFX A 0 er .
SFX A 0 ene .
";

const DIC: &str = "54
fot/AZ
ball/AZ
fotball/A
data/Z
maskin/AZ
datamaskin/A
sekk/AZ
hage/AZ
barnehage/A
barn/Z
stor
mann/AZ
stormann/A
fri
tid/AZ
fritid/A
lese
bok/AZ
lesebok/A
gang/AZ
engang
en
vi
spilte
gøy
er
lese
leser
leste
danse
danser
danset
dansa
snakka
snakkar
tenke
tenkte
feile
feiler
lage
renne
renner
vente
boka
se
helle
kaffe
hager
romaner
skrive
skriver
kaster
kastet
kaste
";

pub(super) fn dictionary() -> AffixDict {
    AffixDict::from_hunspell(AFF, DIC, &[]).unwrap_or_default()
}
