//! A plugin that declares a bit of everything and implements nothing: what the IDE gets from it
//! are the defaults of `Plugin`.

use xm_plugin_api::guest::Plugin;

struct Quiet;

impl Plugin for Quiet {}

xm_plugin_api::export_plugin!(Quiet);
