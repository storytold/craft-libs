//! The gender of common French nouns: lists and endings written for this crate, since the
//! dictionary has none. A noun of two genders (`tour`, `livre`, `mode`, `ministre`) is left out.

use super::context::Lexicon;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Gender {
    Masculine,
    Feminine,
}

const FEMININE: &str = "maison voiture table chaise porte fenêtre rue ville école classe page image photo idée année journée soirée matinée semaine \
heure minute seconde nuit fille femme mère sœur tante cousine nièce dame personne famille équipe lettre phrase langue parole \
voix histoire vie chose fois place plage mer rivière montagne forêt campagne terre lune étoile pluie neige fleur feuille \
herbe pomme poire fraise banane carotte salade viande soupe sauce bière eau boisson bouteille tasse assiette fourchette \
cuillère cuisine chambre salle douche clé clef lampe télévision radio musique chanson danse fête carte boîte lunette robe \
jupe chemise veste chaussure main tête jambe bouche oreille dent peau santé maladie fièvre douleur joie peine peur colère \
envie chance faute erreur question réponse règle loi guerre paix force faiblesse vitesse façon manière sorte méthode \
technique science recherche étude leçon matière note épreuve copie liste ligne colonne cellule fiche base fonction valeur \
variable adresse date facture commande entreprise société banque usine boutique pharmacie église gare route autoroute rame \
moto bicyclette roue machine touche souris caméra application mise série suite forme couleur taille largeur hauteur \
longueur température saison zone région île côte frontière capitale tomate pâte farine pêche cerise poule vache chèvre \
chienne chatte ambiance alarme arme armée aventure bague barbe blague bourse bougie branche brosse caisse cause ceinture \
chaîne chaleur charge cible colline communauté conduite conférence confiance connaissance conséquence coupe course cravate \
crise croix culture cuisse dette dépense dispute donnée énergie épaule espèce étagère étape excuse expérience foule fuite \
galerie gamme gorge grève grippe guitare habitude haine honte horloge hypothèse injure jeunesse larme logique lumière mairie \
mémé mesure mine moitié monnaie montre naissance nature navette norme nourriture odeur ombre opinion paire partie pause \
pensée perte phase pièce pierre piscine piste planète plante poche poésie police possibilité poubelle poussière prière prison \
preuve promesse propriété province puissance qualité quantité queue racine raison rencontre réunion requête revue rubrique \
salive scène selle semelle signature situation solitude somme sonnerie source syllabe tâche tarte tempête tendance tente \
théorie tranche tribu troupe vaisselle valise vente vérité victime victoire vigne virgule vitre limite marque vacance";

const MASCULINE: &str = "chien chat cheval oiseau poisson garçon homme père frère oncle cousin neveu fils ami voisin monsieur mari roi pays monde jour \
mois an matin soir midi temps moment siècle travail métier bureau ordinateur téléphone écran clavier fichier dossier document \
texte mot nom prénom numéro chiffre problème système programme projet plan résultat exemple exercice cours examen diplôme \
lycée collège musée théâtre cinéma film jeu jouet ballon sport match stade restaurant café thé vin lait jus pain fromage \
beurre sucre sel poivre riz œuf gâteau chocolat repas déjeuner dîner plat verre couteau bol lit canapé fauteuil mur toit sol \
plafond jardin arbre bois lac fleuve océan ciel soleil vent nuage orage feu bruit silence corps bras pied doigt nez œil cou \
dos ventre cœur sang docteur hôpital médicament pantalon chapeau manteau sac bateau avion train bus métro vélo \
camion billet voyage hôtel château pont chemin quartier village département magasin marché prix argent euro compte contrat \
client service salaire patron employé président gouvernement parti vote droit devoir choix but espoir rêve \
amour bonheur malheur plaisir désir besoin effort danger risque secret mensonge sentiment caractère esprit courage talent \
défaut avantage groupe nombre niveau point angle cercle tableau dessin crayon stylo papier cahier livret journal magazine \
article titre chapitre paragraphe tiroir balcon ascenseur escalier couloir bouton câble logiciel navigateur serveur réseau \
site lien message courriel mail code langage serpent accident accord acteur appartement appel appétit arrêt art aspect \
automne avenir avis bagage bain baiser banc bâtiment bijou bilan bonbon bord bouquet cadeau cadre calcul camp canal candidat \
cas centre champ changement chant charbon chauffeur citron climat clou coin colis combat comité commerce concert concours \
conflit congé conseil conte contenu contrôle corbeau costume côté coup courrier cri croissant débat début décès décor degré \
délai départ détail diable dieu discours disque divorce domaine don doute drapeau écart échec éclair effet élan emploi \
endroit enfer ennemi ennui entretien étage état été événement excès exploit facteur festival feutre fond format \
four frigo front fruit fusil gant garage gaz genou genre geste goût grain hasard hiver horaire horizon humour impôt incendie \
incident instant institut instrument intérêt jambon jeudi joueur jugement lapin légume lieu lundi luxe maïs mardi \
mariage membre menu mercredi métal mètre meuble micro miel milieu miroir modèle montant moteur moustique mouton mouvement \
muscle noyau objet orteil os outil ouvrage panier paquet parapluie parc parcours parent parfum parking pas passé passeport \
peigne peuple piano piège plancher pneu poids poème poignet policier port porc portefeuille pouce poulet pouvoir principe \
printemps procès produit profit progrès propos public quai quart radis raisin rapport rayon record refus regard \
regret rendez-vous reste retard retour réveil rideau roman rythme sable salon samedi savon schéma secteur séjour sens signal \
signe singe slogan soin sommeil sommet son souci souffle souhait soupçon sourire souvenir spectacle squelette style succès \
sud sujet symbole symptôme tabac tapis tarif taux téléviseur témoin terrain thème tigre timbre tissu trafic traitement trajet \
trésor triomphe trottoir trou tube tunnel type univers vainqueur vendredi verbe verger vernis virage visage vocabulaire \
volcan volume zéro zoo";

/// Nouns whose ending says another gender than theirs, and words with such an ending that are no
/// noun or have both genders.
const EXCEPTIONS: &[&str] = &[
    "bastion",
    "cation",
    "anion",
    "comité",
    "quartette",
    "quintette",
    "sextette",
    "septette",
    "chouette",
    "musette",
    "karité",
    "silence",
    "jument",
    "page",
    "image",
    "plage",
    "cage",
    "rage",
    "nage",
    "sage",
    "sauvage",
    "volage",
    "eau",
    "peau",
    "noir",
];
const FEMININE_ENDINGS: &[&str] = &["tion", "sion", "ité", "ette", "ance", "ence"];
const MASCULINE_ENDINGS: &[&str] = &["ment", "isme", "age", "eau", "oir"];

/// The gender of the singular noun `word`, when sure.
pub(super) fn of(word: &str, lexicon: &Lexicon) -> Option<Gender> {
    use Gender::{Feminine, Masculine};
    let among = |list: &str| list.split_whitespace().any(|w| w == word);
    if among(FEMININE) {
        return Some(Feminine);
    }
    if among(MASCULINE) {
        return Some(Masculine);
    }
    let ends = |list: &[&str]| list.iter().any(|e| word.len() > e.len() + 1 && word.ends_with(e));
    // `limité`, `avance`, `partage`: a participle or a verb form is left alone.
    if EXCEPTIONS.contains(&word) || word.ends_with("squelette") || !lexicon.0.is_entry(word) || lexicon.root(word, &["é", "e"]).is_some() {
        return None;
    }
    // An adverb (`une vraiment bonne idée`) has no plural.
    if word.ends_with("ment") && !lexicon.0.check(&format!("{word}s")) {
        return None;
    }
    if ends(FEMININE_ENDINGS) {
        Some(Feminine)
    } else if ends(MASCULINE_ENDINGS) {
        Some(Masculine)
    } else {
        None
    }
}
