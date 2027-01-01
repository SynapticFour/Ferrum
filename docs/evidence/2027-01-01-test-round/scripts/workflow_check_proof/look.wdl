version 1.0

# One small step for the failure cases of `workflow-check run --proof`:
# reads the input completely, so that a wrong or broken file cannot go unnoticed.
task look {
  input {
    File f
    Int wait = 0
  }
  command <<<
    set -e
    sleep ~{wait}
    sha256sum < "~{f}" | cut -d' ' -f1 > sum
    wc -c < "~{f}" | tr -d ' ' > bytes
  >>>
  output {
    String sha256 = read_string("sum")
    String bytes = read_string("bytes")
  }
  runtime {
    docker: "ubuntu:24.04"
    cpu: 1
    memory: "1 GB"
  }
}

workflow look_at {
  input {
    File f
    Int wait = 0
  }
  call look { input: f = f, wait = wait }
  output {
    String sha256 = look.sha256
    String bytes = look.bytes
  }
}
