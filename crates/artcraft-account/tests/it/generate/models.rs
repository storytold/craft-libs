//! The models a person can choose and the price of the settings.
use super::*;
use crate::fake::{busy, status};
use craft_artcraft_account::ErrorKind;
use craft_artcraft_account::generate::Model;

fn read(models: Vec<Value>) -> Result<Vec<Model>, Error> {
    let studio = Studio::new();
    studio.always(MODELS, move || model_list(&models));
    studio.generator.models(&CancelToken::new())
}

fn without(field: &str) -> Value {
    with(field, Value::Null)
}

fn with(field: &str, value: Value) -> Value {
    let mut entry = model("nano_banana_3");
    entry[field] = value;
    entry
}

#[test]
fn a_model_has_the_choices_that_are_known_here() {
    let mut entry = model("nano_banana_3");
    entry["aspect_ratio_options"] = json!(["auto", "square", "square", "a_new_one", 5, "tall_nine_by_sixteen"]);
    entry["aspect_ratio_default"] = json!("auto");
    entry["resolution_options"] = json!(["half_k", "four_k", "one_k"]);
    entry["text_prompt_max_length"] = json!(2000);
    let models = read(vec![entry]).unwrap();
    let [only] = models.as_slice() else { panic!("{models:?}") };
    assert_eq!((only.id.as_str(), only.name.as_str(), only.description_limit), ("nano_banana_3", "Three", Some(2000)));
    assert_eq!((only.shapes.as_slice(), only.default_shape), ([Shape::Square, Shape::NineBySixteen].as_slice(), Shape::Square));
    assert_eq!((only.sizes.as_slice(), only.default_size), ([Size::FourK, Size::OneK].as_slice(), Size::OneK));
}

#[test]
fn entries_that_cannot_be_used_are_left_out_and_the_rest_stays() {
    let good = model("nano_banana_2p1");
    let bad = [
        with("is_disabled", json!(true)),
        with("text_prompt_supported", json!(false)),
        with("model", json!("another_model")),
        with("aspect_ratio_options", json!(["auto"])),
        without("aspect_ratio_options"),
        without("resolution_options"),
        without("model"),
        json!("text"),
        Value::Null,
        good.clone(),
    ];
    for entry in bad {
        let left = read(vec![entry.clone(), good.clone()]).unwrap();
        assert_eq!(left.iter().map(|model| model.id.as_str()).collect::<Vec<_>>(), ["nano_banana_2p1"], "{entry}");
    }
    let unnamed = read(vec![without("full_name")]).unwrap();
    assert_eq!(unnamed[0].name, "nano_banana_3");
}

#[test]
fn a_list_without_a_usable_model_is_an_error() {
    for models in [vec![], vec![model("another_model")], vec![with("is_disabled", json!(true))]] {
        assert_eq!(read(models).unwrap_err().kind, ErrorKind::Provider);
    }
}

#[test]
fn a_setting_that_is_not_offered_gets_no_price_request() {
    let studio = Studio::new();
    let not_offered = [
        Settings { size: Size::FourK, ..settings() },
        Settings { shape: Shape::ThreeByTwo, ..settings() },
        Settings { model: ModelId::new("another_model"), ..settings() },
    ];
    for settings in not_offered {
        let error = studio.generator.quote(&settings, &CancelToken::new()).unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidRequest, "{settings:?}");
    }
    assert_eq!((studio.asked(COST), studio.asked(MODELS)), (0, 1), "the list is read once");
}

#[test]
fn a_price_that_is_not_a_whole_number_of_credits_is_no_price() {
    let answers: [fn() -> Reply; 5] = [
        || json(r#"{"success":true,"is_free":true}"#),
        || json(r#"{"success":true,"cost_in_credits":null}"#),
        || json(r#"{"success":true,"cost_in_credits":-5}"#),
        || json(r#"{"success":true,"cost_in_credits":"5"}"#),
        || json(r#"{"success":true,"cost_in_credits":5.5}"#),
    ];
    for answer in answers {
        let studio = Studio::new();
        studio.always(COST, answer);
        assert_eq!(studio.generator.quote(&settings(), &CancelToken::new()).unwrap_err().kind, ErrorKind::Provider);
    }
    let studio = Studio::new();
    studio.always(COST, || status(429));
    assert_eq!(studio.generator.quote(&settings(), &CancelToken::new()).unwrap_err().kind, ErrorKind::RateLimited);
    studio.always(MODELS, || busy("1"));
    studio.generator.models(&CancelToken::new()).ok();
    assert_eq!(studio.paid(), 0);
}

#[test]
fn names_can_be_kept_as_text() {
    for shape in [Shape::Square, Shape::TwentyOneByNine] {
        assert_eq!(Shape::named(shape.as_str()), Some(shape));
    }
    assert_eq!((Size::named(Size::TwoK.as_str()), Size::named("auto")), (Some(Size::TwoK), None));
}
