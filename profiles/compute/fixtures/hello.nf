// Profile `compute` proof (deploy/scripts/ci-profile.sh): WES runs this with
// FERRUM_WES_EXECUTOR=local, workflow_params {"word": "..."} and a
// workflow_attachment named attached.txt (WES stages it in the launch directory).
params.word = 'unset'

process greet {
  input: val attached
  output: path 'greeting.txt'
  script: "echo hello ${params.word} ${attached} > greeting.txt"
}

workflow { greet(file("${launchDir}/attached.txt").text.trim()) }
