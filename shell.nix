{ pkgs ? import <nixpkgs> {} }:
  let 
    gpp14 = pkgs.linkFarm "g++-14" [
      { name = "bin/g++-14"; path = "${pkgs.gcc14}/bin/g++"; }
    ];
  in
    pkgs.mkShell {
      hardeningDisable = [ "fortify" ];
      nativeBuildInputs = [
        gpp14
        pkgs.jdk25
        pkgs.python3
        pkgs.doxygen
      ];
      JAVA_HOME = "${pkgs.jdk25}";
    }