//! `ekifo scenario`. It opens the world through the read-only baseline and never through `Store`.

use std::path::Path;

use ekifo_core::{Outcome as Result, Refusal, ScenarioSpec, guard::looks_secret};
use ekifo_store::{Baseline, SavedScenario, ScenarioWriter};
use serde_json::json;

use crate::args::{Args, Coordinates, ScenarioAction};
use crate::{Outcome, clock_us, coordinates, read_input, render, show};

pub fn run(args: &Args, action: &ScenarioAction) -> Outcome {
    let baseline = Baseline::open(&args.db)?;
    match action {
        ScenarioAction::Create { file, at } => create(args, &baseline, file, at),
        ScenarioAction::List => {
            let saved = baseline.scenarios()?;
            let json = json!({ "scenarios": saved });
            show(args, &json, || render::scenarios(&saved))
        }
        ScenarioAction::Show { id } => {
            let saved = baseline.scenario(id)?;
            let result = saved.scenario.run(baseline.world())?;
            report(args, &saved, &result)
        }
    }
}

fn create(args: &Args, baseline: &Baseline, file: &Path, at: &Coordinates) -> Outcome {
    let text = read_input(file)?;
    // Before parsing, because the parser's message can quote a value.
    if looks_secret(&text) {
        return Err(ekifo_store::Error::from(Refusal::whole("secret_pattern")).into());
    }
    let spec: ScenarioSpec = serde_json::from_str(&text)
        .map_err(|error| format!("the scenario cannot be read: {error}"))?;
    let world = baseline.world();
    let at = coordinates(world, at)?;
    let mut writer = ScenarioWriter::open(&args.db)?;
    let (saved, result) = writer.create(baseline, spec, at, world.present_us(clock_us()?))?;
    report(args, &saved, &result)
}

fn report(args: &Args, saved: &SavedScenario, result: &Result) -> Outcome {
    let json = json!({
        "scenario": saved,
        "reproduced": saved.is_reproduced_by(result),
        "outcome": result,
    });
    show(args, &json, || render::scenario(saved, result))
}
