use std::{
    fs::File,
    io::{self, Read, Write},
    mem::MaybeUninit,
    os::fd::{AsRawFd, FromRawFd, RawFd},
    os::unix::process::CommandExt,
    process::{Child, Command, ExitStatus},
    ptr,
};

pub(crate) const INPUT: RawFd = libc::STDIN_FILENO;
const OUTPUT: RawFd = libc::STDOUT_FILENO;

pub fn run(command: Command) -> io::Result<ExitStatus> {
    let (_restore, settings) = raw_input()?;
    let size = window_size()?;
    let (mut child, mut master) = spawn(command, &settings, &size)?;
    let result = relay(&mut child, &mut master, size);
    drop(master);
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait();
    result?;
    status
}

pub(crate) fn raw_input() -> io::Result<(RestoreTerminal, libc::termios)> {
    let mut settings = MaybeUninit::uninit();
    // On success tcgetattr initializes the termios structure.
    let settings = unsafe {
        check(libc::tcgetattr(INPUT, settings.as_mut_ptr()))?;
        settings.assume_init()
    };
    let mut raw = settings;
    unsafe {
        libc::cfmakeraw(&mut raw);
        check(libc::tcsetattr(INPUT, libc::TCSANOW, &raw))?;
    }
    Ok((RestoreTerminal(settings), settings))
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

fn relay(child: &mut Child, master: &mut File, mut size: libc::winsize) -> io::Result<()> {
    let mut output = io::stdout().lock();
    let mut input_buffer = [0; 8192];
    let mut output_buffer = [0; 8192];
    let mut pending = 0..0;

    loop {
        if child.try_wait()?.is_some() {
            // Background jobs can retain the slave after the shell exits.
            // Flush queued output without waiting for those jobs to close it.
            for _ in 0..8 {
                if !forward_output(master, &mut output, &mut output_buffer)? {
                    break;
                }
            }
            return Ok(());
        }

        let current = window_size()?;
        if (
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
                fd: if pending.is_empty() { INPUT } else { -1 },
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: master.as_raw_fd(),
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

        if fds[1].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0
            && !forward_output(master, &mut output, &mut output_buffer)?
            && fds[1].revents & libc::POLLHUP != 0
        {
            return Ok(());
        }
        if fds[0].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
            // Read directly so a userspace input buffer cannot hide bytes from poll.
            let count =
                unsafe { libc::read(INPUT, input_buffer.as_mut_ptr().cast(), input_buffer.len()) };
            if count == 0 {
                return Ok(());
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
        if fds[1].revents & libc::POLLOUT != 0 {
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

impl Drop for RestoreTerminal {
    fn drop(&mut self) {
        while let Err(error) = unsafe { check(libc::tcsetattr(INPUT, libc::TCSANOW, &self.0)) } {
            if error.kind() != io::ErrorKind::Interrupted {
                break;
            }
        }
    }
}
