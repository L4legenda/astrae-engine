//! Exercise the authored route using screen-space input at a fixed time step.
//! No teleporting, unlocking doors, completing visits or selecting graph nodes
//! directly. A missing prop, broken alias or unreachable seat must fail the run.

use std::time::{Duration, Instant};

use anyhow::{Result, bail, ensure};
use glam::{Vec2, Vec3};
use winit::keyboard::KeyCode;

use crate::dialogue::runtime::DialoguePhase;
use crate::game::{Game, Input};
use crate::paper::PaperAction;
use crate::rooms::Room;

pub(super) fn run(game: &mut Game, screen: Vec2, seconds: f32) -> Result<()> {
    const DT: f32 = 1.0 / 60.0;
    let limit = if seconds > 0.0 {
        seconds.min(120.0)
    } else {
        120.0
    };
    let mut clicked_rack = false;
    let mut clicked_chair = false;
    let mut door = None;
    let mut previous_room = None;
    let mut next_action = 0;
    let mut previous_patient = None;
    let mut saw_visitor = false;
    let mut saw_ending = false;
    let mut cards = 0;
    let mut dialogue = None;
    for frame in 0..(limit / DT).ceil() as usize {
        let now = frame as f32 * DT;
        let mut input = Input {
            screen_size: screen,
            ..Default::default()
        };
        // Waiting for the asset loader must not advance the scripted clock.
        let wait = Instant::now();
        while game.load_progress().is_some() {
            ensure!(
                wait.elapsed() < Duration::from_secs(60),
                "Timed out loading {:?}",
                game.room
            );
            game.update(0.0, &input);
            std::thread::sleep(Duration::from_millis(1));
        }
        if let Some(error) = game.last_error() {
            bail!("At {now:.2}s in {:?}: {error}", game.room);
        }
        let office = game
            .office
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Office failed to start"))?;
        if previous_room != Some(game.room) {
            println!(
                "t={now:.2} room={:?} earnings={}",
                game.room, office.patients.earnings
            );
            previous_room = Some(game.room);
            next_action = frame + 20;
        }
        if let Some(actor) = &game.location {
            saw_visitor |= actor.intruder.is_some();
        }
        if let Some(ending) = &game.ending
            && ending.elapsed >= 3.0
        {
            ensure!(
                cards == 3 && office.patients.is_complete() && office.patients.earnings == 15_000,
                "Incorrect shift outcome: {cards} forms, {} earned",
                office.patients.earnings
            );
            ensure!(
                saw_visitor && saw_ending && office.player.has_robe(),
                "The robe, visitor or final dialogue was skipped"
            );
            println!(
                "t={now:.2} chapter_one_end complete, forms={cards} earnings={} stress={}%",
                office.patients.earnings,
                game.stress.percent()
            );
            return Ok(());
        }
        if game.dialogue.session_id() != dialogue.as_deref() {
            dialogue = game.dialogue.session_id().map(str::to_owned);
            if let Some(id) = &dialogue {
                println!("t={now:.2} dialogue={id}");
                saw_ending |= id == "chapter_one_end";
                next_action = frame + 45;
            }
        }
        if frame >= next_action {
            let point = |pos| office.camera.project_to_screen(pos, screen);
            if game.uses_paper() {
                if office.camera.clipboard_ready()
                    && game.dialogue.phase() == DialoguePhase::Choices
                {
                    let patient = office.patients.current_index();
                    let row = office
                        .paper_row_world(PaperAction::Choose(patient))
                        .ok_or_else(|| {
                            anyhow::anyhow!("No printed answer for visit {}", patient + 1)
                        })?;
                    input.mouse_position = point(row);
                    input.left_pressed = true;
                    input.left = true;
                    next_action = frame + 12;
                    cards += 1;
                }
            } else if game.has_active_dialogue() {
                input.pressed.insert(match game.dialogue.phase() {
                    DialoguePhase::Choices => KeyCode::Digit1,
                    _ => KeyCode::Space,
                });
                next_action = frame + 18;
            } else if game.room == Room::Office && !office.flow.locks_controls() {
                if office.patients.is_complete()
                    && !office.seated
                    && office.camera.shot == "gameplay"
                {
                    if door.is_none() {
                        input.mouse_position = point(Vec3::new(2.0, 1.2, -2.94));
                        input.left_clicked = true;
                        door = Some(Room::Office);
                    }
                } else if !office.seated && !clicked_rack && office.camera.shot == "gameplay" {
                    input.mouse_position = point(Vec3::new(3.18, 1.0, -2.42));
                    input.left_clicked = true;
                    clicked_rack = true;
                } else if !office.seated && office.player.has_robe() && !clicked_chair {
                    input.mouse_position = point(Vec3::new(-2.55, 0.5, -1.62));
                    input.left_clicked = true;
                    clicked_chair = true;
                } else if office.patients.in_consultation() && office.camera.table_ready() {
                    let patient = office.patients.current_index();
                    if previous_patient != Some(patient) {
                        println!(
                            "t={now:.2} consultation={} earnings={}",
                            patient + 1,
                            office.patients.earnings
                        );
                        previous_patient = Some(patient);
                        next_action = frame + 60;
                    } else {
                        let board = office.props[3].transform.transform_point3(Vec3::Y * 0.01);
                        input.mouse_position = point(board);
                        input.left = true;
                        input.left_pressed = true;
                        next_action = frame + 12;
                    }
                }
            } else if let Some(location) = &game.location
                && door != Some(game.room)
            {
                let target = if game.room == Room::Corridor {
                    Vec3::new(6.0, 1.2, -8.0)
                } else {
                    Vec3::new(-1.35, 0.9, -2.84)
                };
                let ndc = location
                    .camera
                    .view_projection(screen.x / screen.y)
                    .project_point3(target);
                input.mouse_position =
                    Some((ndc.truncate() * Vec2::new(0.5, -0.5) + Vec2::splat(0.5)) * screen);
                input.left_clicked = true;
                door = Some(game.room);
            }
        }
        game.update(DT, &input);
    }
    ensure!(
        seconds > 0.0 && seconds < 120.0,
        "Walkthrough stalled in {:?}, dialogue {:?}, forms {cards}, patient {:?}, error {:?}",
        game.room,
        game.dialogue.session_id(),
        game.office.as_ref().map(|o| o.patients.debug_phase()),
        game.last_error()
    );
    Ok(())
}
