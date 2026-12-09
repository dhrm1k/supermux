use std::{
    fs::File,
    io::{self, Read, Write},
    mem::MaybeUninit,
    os::fd::{AsRawFd, FromRawFd, RawFd},
    os::unix::process::{CommandExt, ExitStatusExt},
    process::{Child, Command, ExitStatus},
    ptr,
    sync::atomic::{AtomicBool, AtomicI32, Ordering},
};

pub(crate) const INPUT: RawFd = libc::STDIN_FILENO;
const OUTPUT: RawFd = libc::STDOUT_FILENO;

static TERMINATION: AtomicI32 = AtomicI32::new(0);
static SUSPEND: AtomicBool = AtomicBool::new(false);

extern "C" fn record_signal(signal: libc::c_int) {
    if signal == libc::SIGTSTP {
        SUSPEND.store(true, Ordering::Relaxed);
    } else {
        let _ = TERMINATION.compare_exchange(0, signal, Ordering::Relaxed, Ordering::Relaxed);
    }
}

pub(crate) struct Signals(Vec<(libc::c_int, libc::sigaction)>);

impl Signals {
    pub(crate) fn install() -> io::Result<Self> {
        TERMINATION.store(0, Ordering::Relaxed);
        SUSPEND.store(false, Ordering::Relaxed);
        let mut handlers = Self(Vec::new());
        // Only record the signal here. The relay and display guards perform
        // process cleanup and terminal restoration outside the handler.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = record_signal as *const () as libc::sighandler_t;
            check(libc::sigemptyset(&mut action.sa_mask))?;
            for signal in [
                libc::SIGHUP,
                libc::SIGINT,
                libc::SIGQUIT,
                libc::SIGTERM,
                libc::SIGTSTP,
            ] {
                let mut previous = MaybeUninit::uninit();
                check(libc::sigaction(signal, &action, previous.as_mut_ptr()))?;
                handlers.0.push((signal, previous.assume_init()));
            }
        }
        Ok(handlers)
    }

    pub(crate) fn suspend_requested(&self) -> bool {
        SUSPEND.swap(false, Ordering::Relaxed)
    }

    pub(crate) fn termination(&self) -> Option<ExitStatus> {
        let signal = TERMINATION.load(Ordering::Relaxed);
        (signal != 0).then(|| ExitStatus::from_raw(signal))
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        for (signal, previous) in self.0.iter().rev() {
            unsafe { libc::sigaction(*signal, previous, ptr::null_mut()) };
        }
    }
}

pub fn run(command: Command) -> io::Result<ExitStatus> {
    let signals = Signals::install()?;
    let (restore, settings) = raw_input()?;
    let size = window_size()?;
    let (mut child, mut master) = spawn(command, &settings, &size)?;
    let result = relay(&mut child, &mut master, size, &signals, &restore);
    drop(master);
    if result.is_err() || signals.termination().is_some() {
        let _ = child.kill();
        let _ = child.wait();
    }
    signals.termination().map_or(result, Ok)
}

pub(crate) fn raw_input() -> io::Result<(RestoreTerminal, libc::termios)> {
    let mut settings = MaybeUninit::uninit();
    // On success tcgetattr initializes the termios structure.
    let settings = unsafe {
        check(libc::tcgetattr(INPUT, settings.as_mut_ptr()))?;
        settings.assume_init()
    };
    let restore = RestoreTerminal(settings);
    restore.apply_raw()?;
    Ok((restore, settings))
}

pub(crate) fn spawn(
    mut command: Command,
    settings: &libc::termios,
    size: &libc::winsize,
) -> io::Result<(Child, File)> {
    let (master, slave) = open_pty(settings, size)?;
    command
        .stdin(slave.try_clone()?)
        .stdout(slave.try_clone()?)
        .stderr(slave);
    // The child has already redirected fd 0 to the slave. These syscalls
    // establish its controlling terminal before exec without allocating.
    unsafe {
        command.pre_exec(|| {
            check(libc::setsid())?;
            check(libc::ioctl(INPUT, libc::TIOCSCTTY, 0))
        });
    }
    let child = command.spawn()?;
    Ok((child, master))
}

pub(crate) fn resize(master: &File, size: &libc::winsize) -> io::Result<()> {
    // The kernel signals the slave's foreground process group on resize.
    unsafe { check(libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ, size)) }
}

fn open_pty(settings: &libc::termios, size: &libc::winsize) -> io::Result<(File, File)> {
    let mut master = -1;
    let mut slave = -1;
    // openpty returns two newly owned descriptors on success.
    unsafe {
        check(libc::openpty(
            &mut master,
            &mut slave,
            ptr::null_mut(),
            settings,
            size,
        ))?;
        let master = File::from_raw_fd(master);
        let slave = File::from_raw_fd(slave);
        check(libc::fcntl(
            master.as_raw_fd(),
            libc::F_SETFD,
            libc::FD_CLOEXEC,
        ))?;
        check(libc::fcntl(
            slave.as_raw_fd(),
            libc::F_SETFD,
            libc::FD_CLOEXEC,
        ))?;
        check(libc::fcntl(
            master.as_raw_fd(),
            libc::F_SETFL,
            libc::O_NONBLOCK,
        ))?;
        Ok((master, slave))
    }
}

fn relay(
    child: &mut Child,
    master: &mut File,
    mut size: libc::winsize,
    signals: &Signals,
    restore: &RestoreTerminal,
) -> io::Result<ExitStatus> {
    let mut output = io::stdout().lock();
    let mut input_buffer = [0; 8192];
    let mut output_buffer = [0; 8192];
    let mut pending = 0..0;
    let mut closed = false;

    loop {
        if let Some(status) = signals.termination() {
            return Ok(status);
        }
        if signals.suspend_requested() {
            restore.suspend()?;
            continue;
        }
        if let Some(status) = child.try_wait()? {
            // Background jobs can retain the slave after the shell exits.
            // Flush queued output without waiting for those jobs to close it.
            for _ in 0..8 {
                if !forward_output(master, &mut output, &mut output_buffer)? {
                    break;
                }
            }
            return Ok(status);
        }

        let current = window_size()?;
        if !closed
            && (
                current.ws_row,
                current.ws_col,
                current.ws_xpixel,
                current.ws_ypixel,
            ) != (size.ws_row, size.ws_col, size.ws_xpixel, size.ws_ypixel)
        {
            resize(master, &current)?;
            size = current;
        }
        let mut fds = [
            libc::pollfd {
                fd: INPUT,
                events: if pending.is_empty() && !closed {
                    libc::POLLIN
                } else {
                    0
                },
                revents: 0,
            },
            libc::pollfd {
                fd: if closed { -1 } else { master.as_raw_fd() },
                events: libc::POLLIN | if pending.is_empty() { 0 } else { libc::POLLOUT },
                revents: 0,
            },
        ];
        // The timeout lets us detect window changes when no bytes are flowing.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, 50) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }

        if fds.iter().any(|fd| fd.revents & libc::POLLNVAL != 0) {
            return Err(io::Error::from_raw_os_error(libc::EBADF));
        }
        if fds[0].revents & (libc::POLLHUP | libc::POLLERR) != 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Terminal disconnected",
            ));
        }

        // After one poll without the master, let a reopened slave produce
        // data again. This also throttles persistent hangup notifications.
        closed = false;
        if fds[1].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0
            && !forward_output(master, &mut output, &mut output_buffer)?
            && fds[1].revents & (libc::POLLHUP | libc::POLLERR) != 0
        {
            // Some commands close every slave descriptor and continue running.
            // Ignore the hung-up master while waiting for the process to exit.
            closed = true;
            pending = 0..0;
        }
        if !closed && fds[0].revents & libc::POLLIN != 0 {
            // Read directly so a userspace input buffer cannot hide bytes from poll.
            let count =
                unsafe { libc::read(INPUT, input_buffer.as_mut_ptr().cast(), input_buffer.len()) };
            if count == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "Terminal disconnected",
                ));
            }
            if count < 0 {
                let error = io::Error::last_os_error();
                if retryable(&error) {
                    continue;
                }
                return Err(error);
            }
            pending = 0..count as usize;
        }
        if !closed && fds[1].revents & libc::POLLOUT != 0 {
            match master.write(&input_buffer[pending.clone()]) {
                Ok(count) => pending.start += count,
                Err(error) if retryable(&error) => {}
                // Read again to drain any final output when the slave closes.
                Err(error) if error.raw_os_error() == Some(libc::EIO) => {}
                Err(error) => return Err(error),
            }
        }
    }
}

// Returns whether there may be more output immediately available.
fn forward_output(
    master: &mut File,
    output: &mut impl Write,
    buffer: &mut [u8],
) -> io::Result<bool> {
    match master.read(buffer) {
        Ok(0) => Ok(false),
        Ok(count) => {
            output.write_all(&buffer[..count])?;
            output.flush()?;
            Ok(true)
        }
        Err(error) if error.kind() == io::ErrorKind::Interrupted => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(false),
        Err(error) if error.raw_os_error() == Some(libc::EIO) => Ok(false),
        Err(error) => Err(error),
    }
}

pub(crate) fn retryable(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

pub(crate) fn window_size() -> io::Result<libc::winsize> {
    let mut size = MaybeUninit::<libc::winsize>::uninit();
    // On success the ioctl initialized the window size.
    unsafe {
        check(libc::ioctl(OUTPUT, libc::TIOCGWINSZ, size.as_mut_ptr()))?;
        Ok(size.assume_init())
    }
}

pub(crate) fn check(result: libc::c_int) -> io::Result<()> {
    if result == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(crate) struct RestoreTerminal(libc::termios);

impl RestoreTerminal {
    fn apply_raw(&self) -> io::Result<()> {
        let mut raw = self.0;
        unsafe { libc::cfmakeraw(&mut raw) };
        Self::set(&raw)
    }

    pub(crate) fn suspend(&self) -> io::Result<()> {
        Self::set(&self.0)?;
        // SIGTSTP has a handler in supermux. SIGSTOP guarantees we stop only after
        // restoring the tty and that SIGCONT resumes at the next statement.
        unsafe { check(libc::kill(libc::getpid(), libc::SIGSTOP))? };
        self.apply_raw()
    }

    fn set(settings: &libc::termios) -> io::Result<()> {
        loop {
            match unsafe { check(libc::tcsetattr(INPUT, libc::TCSANOW, settings)) } {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                result => return result,
            }
        }
    }
}

impl Drop for RestoreTerminal {
    fn drop(&mut self) {
        let _ = Self::set(&self.0);
    }
}
