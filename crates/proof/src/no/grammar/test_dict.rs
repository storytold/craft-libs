//! A tiny synthetic Norwegian Hunspell dictionary for the særskriving tests, written for these
//! tests: the entries and flags are our own, and no data is copied from a dictionary. It compounds by flag (`Z`), so it accepts
//! `fotsekk` by compounding while listing only some compounds itself (`fotball`, `datamaskin`,
//! `barnehage`, `stormann`, `fritid`, `lesebok`, `engang`), a few verb forms for the `å`/`og`
//! tests, and common (`A`, `C`) and neuter (`B`, `D`, `E`) nouns for the agreement tests (`E`
//! also gives an indefinite `-er` plural, for a neuter noun that takes one, like `problem`).
//!
//! After editing the nouns, run `scripts/check-no-test-dict.py` (needs the network) to check their
//! genders against Bokmålsordboka, which the script only queries: nothing from it is stored here.

use crate::affix::AffixDict;

const AFF: &str = "SET UTF-8
TRY eranstldgikmopbvfhjuøåæy
COMPOUNDFLAG Z
COMPOUNDMIN 3
SFX A Y 3
SFX A 0 en .
SFX A 0 er .
SFX A 0 ene .
SFX B Y 2
SFX B 0 et .
SFX B 0 ene .
SFX C Y 3
SFX C 0 n .
SFX C 0 r .
SFX C 0 ne .
SFX D Y 3
SFX D 0 t .
SFX D 0 r .
SFX D 0 ne .
SFX E Y 3
SFX E 0 et .
SFX E 0 ene .
SFX E 0 er .
";

const DIC: &str = "209
fot/AZ
ball/AZ
fotball/A
data/Z
maskin/AZ
datamaskin/A
sekk/AZ
hage/CZ
barnehage/C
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
roman/A
skrive
skriver
kaster
kastet
kaste
hus/B
bil/A
eple/D
bad
baden
badet
bo
bor
kast/B
hoppe
hopp
hopper
hopperen
flere
fleren
problem/E
bodde
selge
selger
greie
greide
vene
venter
skriv
skrivet
sette
setter
sete
bite
biter
bie
støtte
støtten
støttet
støtter
kort/B
tur/A
sei/A
seieren
krevende
lager
lagde
lit/A
gutt/A
vie
vier
viet
vite
måte/C
måtte
gå
gåtur/A
drikke
drikker
drakk
vann/BZ
dør/A
drikkevann/B
kjent
kjente
kjentmann/A
brann/A
brenne
skål/A
skåla
skåle
skålte
lys/B
ide/C
ventar
koste
kostar
kose
lake/C
lakenet
sko
skoen
skade
skaden
skader
skadet
varm
varme
varmt
varmtvann/B
frisk
friske
luft/A
friskluft/A
rød
blinke
blinker
blinket
liker
ny
fin
spille
hente
henter
hentet
fortalte
neste
nesten
møte/D
femte
femten
år/B
dyr/B
ved/A
lyse
lyser
lyste
lysere
farge/C
vandre
vandrer
vandreren
vår
åpne
åpner
åpnet
døde
døden
kjøp/B
kjøpt
møtte
planlegger
lukke
lukker
lukket
løp/B
gode/D
venn/A
gamle
skrev
skrevet
varme
varmer
varmet
varmere
klær
hente
henter
hentet
like
likte
trudde
starte
komme
kommer
kom
kommet
film/AB
samtale/CD
startar
";

pub(super) fn dictionary() -> AffixDict {
    #[allow(clippy::expect_used)]
    AffixDict::from_hunspell(AFF, DIC, &[]).expect("the test dictionary parses")
}

/// The test dictionary without the words `left_out`, for a dictionary that lacks a form.
pub(super) fn dictionary_without(left_out: &[&str]) -> AffixDict {
    let entries: Vec<&str> = DIC.lines().skip(1).filter(|e| !left_out.contains(&e.split('/').next().unwrap_or(e))).collect();
    let dic = format!("{}\n{}\n", entries.len(), entries.join("\n"));
    #[allow(clippy::expect_used)]
    AffixDict::from_hunspell(AFF, &dic, &[]).expect("the test dictionary parses")
}
