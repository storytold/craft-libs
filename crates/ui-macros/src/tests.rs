//! The registration gate the component derive reads from the package manifest.

#[test]
fn registration_is_gated_only_when_the_package_declares_suite() {
    let declared = "[package]\nname = \"app\"\n\n[features]\nsuite = [\"craft-ui/testing\"]\n";
    assert!(crate::component::declares_suite_in(declared));
    let undeclared = "[package]\nname = \"gallery\"\nsuite = 1\n\n[dependencies]\nsuite = \"1\"\n";
    assert!(!crate::component::declares_suite_in(undeclared));
    assert!(!crate::component::declares_suite_in(""));
}

/// A deprecated type can derive its traits without a warning in the crate that declares it.
#[test]
fn impls_for_a_deprecated_type_allow_naming_it() {
    use quote::quote;
    let allows = |tokens: proc_macro2::TokenStream| tokens.to_string().matches("allow (deprecated)").count();
    let cases = [
        (
            quote!(
                #[env(style)]
                enum Look {
                    Plain,
                }
            ),
            0,
        ),
        (
            quote!(
                #[deprecated(note = "use `Other`")]
                #[env(style)]
                enum Look {
                    Plain,
                }
            ),
            3,
        ),
        (
            quote!(
                #[env(style)]
                enum Look {
                    Plain,
                    #[deprecated]
                    Old,
                }
            ),
            3,
        ),
        (
            quote!(
                #[env(style)]
                struct Look {
                    #[deprecated]
                    old: bool,
                }
            ),
            3,
        ),
    ];
    for (input, expected) in cases {
        let env = crate::env::derive(input.clone()).expect("EnvValue");
        let memo = crate::memo::derive(input.clone()).expect("MemoProps");
        // `EnvValue`, its style marker and `MemoProps`.
        assert_eq!(allows(env) + allows(memo), expected, "{input}");
    }
}
