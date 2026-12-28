//! Stories of `AboutDialog`: the About tab (centred, listed, column and sidebar), the Contributors tab with a PR-only
//! contributor, the Licenses tab, and an app tab.

use super::{
    AboutAppTab, AboutColumn, AboutDialog, AboutFact, AboutFeatured, AboutImage, AboutInfo, AboutLayout, AboutLicense, AboutLink, AboutPages,
    AboutTab, Contributor, Credits, HostedAbout, ModelCredit,
};
use crate::contract::Show as _;
use crate::dialog::stories::hosted;
use crate::display::Text;
use crate::sections::{DialogRole, FooterButton};
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::{Color32, ColorImage, Ui};
use std::sync::{Arc, LazyLock};

/// A diagonal gradient standing for the app's mark.
fn mark() -> Arc<ColorImage> {
    const SIDE: usize = 32;
    let pixels = (0..SIDE * SIDE).map(|at| Color32::from_rgb((at % SIDE * 255 / SIDE) as u8, (at / SIDE * 255 / SIDE) as u8, 160)).collect();
    Arc::new(ColorImage::new([SIDE, SIDE], pixels))
}

fn info(community: bool, with_mark: bool) -> AboutInfo {
    let mut info = AboutInfo::new("PhotoCraft", "An open-source, native image editor written in Rust.", "0.42.1 (a1b2c3d, 2026-10-30)")
        .links([AboutLink::new("Website", "https://example.org"), AboutLink::new("Source", "https://example.org/source")])
        .built_with("egui · wgpu");
    if community {
        info = info.community(AboutLink::new("Join us on Discord", "https://discord.example/join"));
    }
    if with_mark {
        info = info.icon(mark());
    }
    info
}

const TABS: [(&str, AboutTab); 3] = [("About", AboutTab::About), ("Contributors", AboutTab::Contributors), ("Models", AboutTab::Models)];

static CREDITS: LazyLock<Credits> = LazyLock::new(|| {
    Credits::new(
        vec![
            Contributor::new("alice").counts(1, 12).lines(1_200, 200).active("2025-01-02T10:00:00Z", "2025-06-01T10:00:00Z"),
            Contributor::new("bob")
                .display_name("Robert")
                .counts(3, 40)
                .lines(9_000, 4_000)
                .binary(4, 1)
                .active("2025-03-01T10:00:00Z", "2026-01-01T10:00:00Z"),
            Contributor::new("carol").counts(2, 0),
        ],
        vec![ModelCredit::new("Acme", "Big", "1").work(60, 5_000, 100), ModelCredit::new("Acme", "Small", "2").work(1, 3, 0)],
        1_000,
    )
});

#[story(AboutDialog<'static>, covers = [], drive = Drive::Never)]
fn about_dialog(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tab = *data.choice("tab", AboutTab::About, &TABS);
    let community = *data.value("community_button", true);
    let mark = *data.value("mark", true);
    hosted(ui, data, (tab, community, mark), || HostedAbout::new(info(community, mark), CREDITS.clone()).tab(tab))
}

/// The About tab in the listed layout: name, version, blurb and links one to a line, and Close.
#[story(AboutDialog<'static>, covers = [], drive = Drive::Never)]
fn about_dialog_listed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let community = *data.value("community_link", true);
    hosted(ui, data, community, || HostedAbout::new(info(community, false), CREDITS.clone()).layout(AboutLayout::Listed))
}

/// The About tab in the column layout: the mark, name and version, the blurb's lines, the links one to a line and the
/// built-with line, all centred, and Close.
#[story(AboutDialog<'static>, covers = [], drive = Drive::Never)]
fn about_dialog_column(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let community = *data.value("community_link", true);
    hosted(ui, data, community, || {
        let mut column = info(community, false).mark(AboutImage::svg("PhotoCraft", MARK));
        column.blurb = "An open-source, native image editor.\nWritten in Rust.".into();
        HostedAbout::new(column, CREDITS.clone()).layout(AboutLayout::Column)
    })
}

/// The About tab in the column layout from the start edge ([`AboutColumn::Start`]): the mark, name, version and blurb,
/// the community button across the body, the links one to a line with their icons, and Close.
#[story(AboutDialog<'static>, covers = [], drive = Drive::Never)]
fn about_dialog_column_start(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let community = *data.value("community_button", true);
    let mark = *data.value("mark", true);
    hosted(ui, data, (community, mark), || {
        HostedAbout::new(info(community, mark), CREDITS.clone()).layout(AboutLayout::Column).column(AboutColumn::Start)
    })
}

/// The About tab in the sidebar layout: the tabs as a list beside the content, the version with a small Copy button, two
/// large link rows, then label and value rows, and Close.
#[story(AboutDialog<'static>, covers = [], drive = Drive::Never)]
fn about_dialog_sidebar(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tab = *data.choice("tab", AboutTab::About, &TABS);
    let mark = *data.value("mark", true);
    hosted(ui, data, (tab, mark), || {
        let mut info = AboutInfo::new("PhotoCraft", "An open-source, native image editor written in Rust.", "0.42.1 (a1b2c3d, 2026-10-30)")
            .featured([
                AboutFeatured::new("Wiki", "Guides and reference", "wiki.example", "https://wiki.example").icon(craft_behavior::IconId::new("file")),
                AboutFeatured::new("Chat", "Talk with the community", "chat.example/join", "https://chat.example/join")
                    .icon(craft_behavior::IconId::new("globe")),
            ])
            .links([
                AboutLink::new("example.org/photocraft", "https://example.org/photocraft").term("Website"),
                AboutLink::new("example.org/source", "https://example.org/source").term("Source code"),
            ])
            .facts([AboutFact::new("License", "MIT OR Apache-2.0"), AboutFact::new("Copyright", "© 2026 The PhotoCraft contributors")]);
        if mark {
            info = info.mark(AboutImage::svg("PhotoCraft", MARK));
        }
        let languages = AboutAppTab::new("languageData", "Languages", |ui: &mut Ui| {
            Text::new("English (built in)").show(ui);
        });
        HostedAbout::new(info, CREDITS.clone()).layout(AboutLayout::Sidebar).app_tab(languages).tab(tab)
    })
}

/// The About page alone ([`AboutPages::Single`]) in the centred column: no tab strip and no OK, the title row's close x
/// closes it, and the app's button is the footer's only one.
#[story(AboutDialog<'static>, covers = [], drive = Drive::Never, title = "About on a single page")]
fn about_dialog_single(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let action = *data.value("app_button", true);
    hosted(ui, data, action, || {
        let about = HostedAbout::new(info(false, false), CREDITS.clone()).layout(AboutLayout::Column).pages(AboutPages::Single);
        if action { about.action(FooterButton::new("Copy diagnostics", DialogRole::Other)) } else { about }
    })
}

/// The dialog with one app tab after Models, open on it.
#[story(AboutDialog<'static>, covers = [], drive = Drive::Never)]
fn about_dialog_app_tab(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let community = *data.value("community_button", true);
    hosted(ui, data, community, || {
        let languages = AboutAppTab::new("languageData", "Languages", |ui: &mut Ui| {
            Text::new("English (built in)").show(ui);
            Text::new("Français 1.2 · 98% translated").show(ui);
            Text::new("Deutsch 1.1 · 91% translated").show(ui);
        });
        HostedAbout::new(info(community, false), CREDITS.clone()).app_tab(languages).tab(AboutTab::App(0))
    })
}

/// The dialog with the app's own footer button beside OK: a press reports it and leaves the dialog open.
#[story(AboutDialog<'static>, covers = [], drive = Drive::Never, title = "About with an app button")]
fn about_with_action(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let community = *data.value("community_button", true);
    hosted(ui, data, community, || {
        HostedAbout::new(info(community, false), CREDITS.clone()).action(FooterButton::new("Copy diagnostics", DialogRole::Other))
    })
}

/// The dialog as a tool window ([`HostedAbout::modeless`]): no backdrop, and the app behind it stays usable.
#[story(AboutDialog<'static>, covers = [], drive = Drive::Never, title = "About as a tool window")]
fn about_dialog_modeless(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let community = *data.value("community_button", true);
    hosted(ui, data, community, || HostedAbout::new(info(community, false), CREDITS.clone()).modeless())
}

/// The story's app mark: a rounded square with a page corner folded down.
const MARK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><rect x="4" y="4" width="40" height="40" rx="10" fill="#3b6fd8"/><path d="M16 12h12l8 8v16H16z" fill="#ffffff"/><path d="M28 12v8h8z" fill="#c9d8f7"/></svg>"##;

/// The story's suite logo: a dot and a bar, dark ink for a light theme.
const SUITE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="5" cy="8" r="4" fill="#202124"/><rect x="10" y="4" width="4" height="8" rx="1" fill="#202124"/></svg>"##;

/// The suite logo in light ink, for a dark theme.
const SUITE_DARK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="5" cy="8" r="4" fill="#f1f3f4"/><rect x="10" y="4" width="4" height="8" rx="1" fill="#f1f3f4"/></svg>"##;

#[story(AboutDialog<'static>, covers = [], drive = Drive::Never, title = "About with a mark and suite logo")]
fn about_dialog_with_mark(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, AboutTab::About, || {
        let marked = info(true, false).mark(AboutImage::svg("PhotoCraft", MARK)).part_of(AboutImage::svg("Craft Suite", SUITE).dark(SUITE_DARK));
        HostedAbout::new(marked, CREDITS.clone())
    })
}

#[story(AboutDialog<'static>, covers = [], drive = Drive::Never, title = "About with icon links")]
fn about_dialog_icon_links(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    hosted(ui, data, AboutTab::About, || {
        let links = [
            AboutLink::new("Website", "https://example.org").icon(craft_behavior::IconId::new("globe")),
            AboutLink::new("Source", "https://example.org/source").icon(craft_behavior::IconId::new("file")),
        ];
        HostedAbout::new(info(false, false).links(links), CREDITS.clone())
    })
}

/// Two short license texts, standing in for the full texts an app bakes in.
const LICENSE_TEXTS: [(&str, &str); 2] = [
    (
        "MIT License",
        "Permission is hereby granted, free of charge, to any person obtaining a copy\nof this software and associated documentation files (the \"Software\"), to deal\nin the Software without restriction.",
    ),
    (
        "SIL Open Font License 1.1",
        "This Font Software is licensed under the SIL Open Font License, Version 1.1.\nThis license is copied below, and is also available with a FAQ.",
    ),
];

/// The dialog open on the Licenses tab, with two licenses (the License picker shows) or one (it does not).
#[story(AboutDialog<'static>, covers = [], drive = Drive::Never)]
fn about_dialog_licenses(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let several = *data.value("several_licenses", true);
    hosted(ui, data, several, || {
        let count = if several { LICENSE_TEXTS.len() } else { 1 };
        let licenses = LICENSE_TEXTS.iter().take(count).map(|(name, text)| AboutLicense::new(*name, *text));
        HostedAbout::new(info(true, false), CREDITS.clone()).licenses(licenses).tab(AboutTab::Licenses)
    })
}

#[story(AboutDialog<'static>, covers = [], drive = Drive::Never)]
fn about_dialog_contributors(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tab = *data.choice("tab", AboutTab::Contributors, &TABS);
    let community = *data.value("community_button", true);
    hosted(ui, data, (tab, community), || HostedAbout::new(info(community, false), CREDITS.clone()).tab(tab))
}
