use std::sync::Arc;

use crate::{gaia::{model::{GaiaEvalResponse, GaiaRow}, solver::{solve_problem_with_retry, solve_problem_with_retry_in_tool}}, tools::ToolBox};



pub const GAIA_PROMPT: &str = r#"You are a general AI assistant. I will ask you a question.
First, determine if you can solve this problem with your current capabilities and set "is_solvable" accordingly.
If you can solve it, set "is_solvable" to true and provide your answer in "final_answer".
If you cannot solve it, set "is_solvable" to false and explain why in "unsolvable_reason".
Your final answer should be a number OR as few words as possible OR a comma-separated list of numbers and/or strings.
If you are asked for a number, don't use a comma to write your number neither use units such as $ or percent sign unless specified otherwise.
If you are asked for a string, don't use articles, neither abbreviations (e.g., for cities), and write the digits in plain text unless specified otherwise.
If you are asked for a comma-separated list, apply the above rules depending on whether the element is a number or a string."#;


pub async fn evaluate_gaia_with_tool (
    problem: GaiaRow,
    model: &str,
    toolbox: Arc<ToolBox>,
) -> GaiaEvalResponse {
    let result = solve_problem_with_retry_in_tool(model, GAIA_PROMPT, &problem.question, toolbox).await;
    fun_name(problem, model, result)
}

pub async fn evaluate_gaia(problem: GaiaRow, model: &str) -> GaiaEvalResponse {
    let result = solve_problem_with_retry(model, GAIA_PROMPT, &problem.question).await;

    fun_name(problem, model, result)
}

fn fun_name(problem: GaiaRow, model: &str, result: Result<super::model::GaiaOutput, anyhow::Error>) -> GaiaEvalResponse {
    match result {
        Ok(output) => GaiaEvalResponse { 
            task_id: problem.task_id, 
            model: String::from(model), 
            correct: check_correct(&output.final_answer, &problem.final_answer), 
            is_solvable: Some(output.is_solvable), 
            prediction: Some(output.final_answer), 
            answer: problem.final_answer, 
            unsolvable_reason: Some(output.unsolvable_reason), 
            error: None, 
        },
        Err(err) => GaiaEvalResponse { 
            task_id: problem.task_id, 
            model: String::from(model), 
            correct: false, 
            is_solvable: None, 
            prediction: None, 
            answer: problem.final_answer, 
            unsolvable_reason: None, 
            error: Some(err.to_string()), 
        }
    }
}

fn check_correct(prediction: &str, answer: &str) -> bool {
    let prediction = prediction.trim();
    !prediction.is_empty() && prediction.to_lowercase() == answer.trim().to_lowercase()
}