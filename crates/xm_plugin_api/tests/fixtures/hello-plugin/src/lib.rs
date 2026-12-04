//! The smallest xmide plugin: one command that greets the user.

use xm_plugin_api::guest::{self, LogLevel, MessageLevel, Plugin};

struct Hello;

impl Plugin for Hello {
    fn activate() {
        guest::log(LogLevel::Info, "hello plugin activated");
    }

    fn run_command(id: String) -> Result<(), String> {
        match id.as_str() {
            "say-hello" => {
                guest::show_message(MessageLevel::Info, "Hello from a plugin");
                Ok(())
            }
            _ => Err(format!("unknown command: {id}")),
        }
    }
}

xm_plugin_api::export_plugin!(Hello);
