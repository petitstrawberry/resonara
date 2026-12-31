#[path = "../shared/build_plugin.rs"]
mod build_plugin;

fn main() {
    build_plugin::link("resonara-freeverb.clap");
}
