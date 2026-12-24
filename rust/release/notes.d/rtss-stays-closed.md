# Frame limiter
- **RTSS stays closed once you have closed it.** At the end of a stream, and after a crash of the host, Rubylight could start RivaTuner Statistics Server again just to put your frame limit back, and close it once more while a game was running. Now it only corrects the saved limit ([#361](https://github.com/RamazanKara/Rubylight/issues/361)).
- **Your own frame limit comes back** also when you open RTSS again during a stream.
