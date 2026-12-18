// Profile `compute` proof (deploy/scripts/ci-profile.sh): WES runs this with
// FERRUM_WES_EXECUTOR=local and workflow_params {"word": "..."}.
params.word = 'unset'

process greet {
  output: path 'greeting.txt'
  script: "echo hello ${params.word} > greeting.txt"
}

workflow { greet() }
