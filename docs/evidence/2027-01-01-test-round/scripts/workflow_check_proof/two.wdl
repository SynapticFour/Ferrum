version 1.0

# Two inputs that may have the same file name, such as reads.fastq of two samples.
task both {
  input {
    File x
    File y
  }
  command <<<
    set -e
    for f in "~{x}" "~{y}"; do sha256sum < "$f" | cut -d' ' -f1; done
  >>>
  output {
    Array[String] sha256 = read_lines(stdout())
  }
  runtime {
    docker: "ubuntu:24.04"
    cpu: 1
    memory: "1 GB"
  }
}

workflow two {
  input {
    File x
    File y
  }
  call both { input: x = x, y = y }
  output {
    Array[String] sha256 = both.sha256
  }
}
