# vdeptools

Scripts used to lint ReduxLib source files and verify that Javadoc/Doxygen code examples compile.
All scripts use only the Python standard library and are wired directly into Gradle:

- `./gradlew checkCopyright` — verifies MPL-2.0 copyright headers via `check_copyright.py`
- `./gradlew checkJavaSnippets` — extracts Javadoc snippets via `javadoc.py` and compiles them via the `snippets` Java source set
- `./gradlew checkCppSnippets` — extracts Doxygen snippets via `doxygen.py` and compiles them against `ReduxLib` headers
- `./gradlew checkSnippets` — runs all three checks
