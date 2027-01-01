//! Makes a key without the window: `make image.iso "SanDisk Ultra" [help]`. The name must match exactly
//! one key. With "help", Windows Setup gets every answer the interface offers.

use bootiso_lib::answers::{xml, Choices};
use bootiso_lib::job::{run, Job};
use std::sync::atomic::AtomicBool;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut found: Vec<_> = bootiso_disks::list().expect("list").into_iter().filter(|d| d.key && d.name == args[2]).collect();
    assert_eq!(found.len(), 1, "exactly one key must have this name");
    let help = args.get(3).is_some_and(|a| a == "help");
    let answers = xml(Choices { old_pc: help, local_account: help, privacy: help });
    let job = Job { source: args[1].clone().into(), disk: found.remove(0), answers };
    let mut last = (None, 0);
    let result = run(&job, &AtomicBool::new(false), |p| {
        let now = (Some(p.step), p.done * 4 / p.total.max(1));
        if now != last {
            last = now;
            println!("{p:?}");
        }
    });
    println!("{result:?}");
}
