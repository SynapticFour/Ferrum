version 1.0

# The smallest workflow with a container, for part D of `workflow-check run --proof`.
task greet {
  input {
    String name
    Int code
  }
  command <<<
    echo "hello ~{name}"
    exit ~{code}
  >>>
  output {
    String text = read_string(stdout())
  }
  runtime {
    docker: "ubuntu:24.04"
  }
}

workflow hello {
  input {
    String name
    Int code = 0
  }
  call greet { input: name = name, code = code }
  output {
    String text = greet.text
  }
}
