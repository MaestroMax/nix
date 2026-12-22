mod shapes;
mod updates;

#[cxx::bridge]
pub mod ffi {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct AttrPlain {
        name: u32,
        value: u32,
    }
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct EvaluatedAttr {
        name: String,
        value: u32,
        line: u32,
    }
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct UpdateReport {
        attrs: Vec<EvaluatedAttr>,
        size: u32,
        layer_count: u32,
        is_full: bool,
        is_layered: bool,
        is_sorted: bool,
        checks: String,
    }
    unsafe extern "C++" {
        include!("shim.hh");
        fn nix_init();
        fn run_iterator_script(attrs: &[AttrPlain], layer_lengths: &[u32], script: &[u8]) -> Vec<AttrPlain>;
        fn bindings_size(attrs: &[AttrPlain], layer_lengths: &[u32]) -> u32;
        fn evaluate_update(source: &str, threshold: u32) -> Result<UpdateReport>;
    }
}

//VC: print one verdict line, and exit with failure as soon as a model is broken
pub fn report<T, E: std::fmt::Display>(model: &str, started: std::time::Instant, result: Result<klaw::Coverage<T>, E>) {
    match result {
        Ok(covered) => {
            println!("PASS {model} in {:.1?}: {:?}", started.elapsed(), covered.stats)
        }
        Err(error) => {
            println!("FAIL {model} in {:.1?}: {error}", started.elapsed());
            std::process::exit(1);
        }
    }
}

fn main() {
    ffi::nix_init();
    let chosen = std::env::args().nth(1).unwrap_or("all".to_string());
    let models: [(&str, fn(&str)); 9] = [
        ("shapes-2-names-8-layers", shapes::two_names_eight_layers),
        ("shapes-3-names-5-layers", shapes::three_names_five_layers),
        ("shapes-5-names-3-layers", shapes::five_names_three_layers),
        ("shapes-single-attr-8-layers", shapes::single_attributes_eight_layers),
        ("scripts", shapes::iterator_scripts),
        ("updates-structure", updates::structure),
        ("updates-long-chain", updates::long_chain),
        ("updates-default-threshold", updates::default_threshold),
        ("updates-inline-chain", updates::inline_chain),
    ];
    //VC: these two take longer, so they only run when asked for by name
    if chosen == "shapes-3-names-8-layers" {
        return shapes::three_names_eight_layers(&chosen);
    }
    if chosen == "updates-structure-3-steps" {
        return updates::structure_three_steps(&chosen);
    }
    for (name, run) in models {
        if chosen == "all" || chosen == name {
            run(name);
        }
    }
}
