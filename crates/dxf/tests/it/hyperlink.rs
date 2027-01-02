//! The hyperlink of an object in its extended data.

use craft_dxf::hyperlink::{Group, Hyperlink, read, write};

type Run = Vec<(i32, String)>;

fn run(groups: &[(i32, &str)]) -> Run {
    groups.iter().map(|(code, value)| (*code, (*value).to_string())).collect()
}

fn link(url: &str, description: &str, location: &str) -> Hyperlink {
    Hyperlink { url: url.into(), description: description.into(), location: location.into() }
}

fn link_in(run: &Run) -> Option<Hyperlink> {
    read(run.iter().map(|(code, value)| (*code, value.as_str())))
}

fn with(run: &Run, link: &Hyperlink) -> Run {
    let groups = write(run.iter().map(|(code, value)| (*code, value.as_str())), link);
    groups.into_iter().map(|g| if let Group::New(code, value) = g { (code, value) } else { kept(run, &g) }).collect()
}

fn kept(run: &Run, group: &Group) -> (i32, String) {
    let Group::Kept(at) = group else { panic!("{group:?} is new") };
    run[*at].clone()
}

/// What is set is read back the same, and every list that is opened is closed.
#[test]
fn a_link_is_read_back_as_set() {
    for l in [link("u", "", ""), link("u", "d", ""), link("u", "", "p"), link("u", "d", "p"), link("", "d", "p"), link("", "", "p")] {
        let new = with(&Run::new(), &l);
        assert_eq!(link_in(&new).as_ref(), Some(&l));
        let count = |brace: &str| new.iter().filter(|(code, value)| *code == 1002 && value == brace).count();
        assert_eq!(count("{"), count("}"), "{new:?}");
        assert_eq!(with(&new, &link("", "d", "")), Run::new(), "a link that leads nowhere is none");
    }
}

#[test]
fn a_place_in_the_drawing_itself_has_an_address() {
    assert_eq!(link("", "d", "Sheet 2").address(), "#Sheet 2");
    assert_eq!(link("plan.dwg", "d", "Sheet 2").address(), "plan.dwg");
}

/// Changing a link keeps the groups that are no part of what is known of it.
#[test]
fn what_is_not_known_of_a_link_stays() {
    let flags = [(1002, "{"), (1071, "1"), (1002, "}")];
    let mut groups = vec![(1000, "u"), (1002, "{"), (1000, "d"), (1000, "p"), (1000, "third")];
    groups.extend(flags);
    groups.extend([(1002, "}"), (1002, "{"), (1000, "more"), (1002, "}")]);
    let mut x = run(&groups);
    assert_eq!(link_in(&x), Some(link("u", "d", "p")));
    for l in [link("v", "e", ""), link("v", "", ""), link("w", "f", "q")] {
        x = with(&x, &l);
        assert_eq!(link_in(&x).as_ref(), Some(&l));
        assert!(x.windows(3).any(|w| w == run(&flags)), "{x:?}");
        assert!(["third", "more"].iter().all(|v| x.iter().any(|(_, value)| value == v)));
    }
}

/// Changing one text of a link leaves the others as written, spaces included.
#[test]
fn what_is_not_changed_of_a_link_stays_as_written() {
    let mut groups = [(1000, " u "), (1002, "{"), (1000, " Door 7 "), (1000, " p "), (1002, "}")];
    let new = with(&run(&groups), &link("v", "Door 7", "p"));
    groups[0].1 = "v";
    assert_eq!(new, run(&groups));
}

/// Data that is no link, or a broken one, reads as what is there and never fails.
#[test]
fn broken_data_is_read_as_far_as_it_goes() {
    for (groups, want) in [
        (&[][..], None),
        (&[(1000, " ")], None),
        (&[(1002, "}"), (1002, "}"), (1000, "u")], None),
        (&[(1000, "u"), (1002, "{"), (1002, "{"), (1000, "x")], Some(link("u", "", ""))),
    ] {
        let x = run(groups);
        assert_eq!(link_in(&x), want, "{groups:?}");
        for l in [link("v", "d", "p"), link("", "", "p")] {
            assert_eq!(link_in(&with(&x, &l)), Some(l), "{groups:?}");
        }
    }
}
