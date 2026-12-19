using System;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.Win32.SafeHandles;

public static class ContrastJob
{
    private const int OutputLimit = 16384;
    [StructLayout(LayoutKind.Sequential)]
    private struct BasicLimits
    {
        public long PerProcess, PerJob;
        public uint Flags;
        public UIntPtr MinimumWorkingSet, MaximumWorkingSet;
        public uint ActiveLimit;
        public UIntPtr Affinity;
        public uint Priority, Scheduling;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct ExtendedLimits
    {
        public BasicLimits Basic;
        public ulong ReadOps, WriteOps, OtherOps, ReadBytes, WriteBytes, OtherBytes;
        public UIntPtr ProcessMemory, JobMemory, PeakProcessMemory, PeakJobMemory;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Accounting
    {
        public long User, Kernel, PeriodUser, PeriodKernel;
        public uint PageFaults, Total, Active, Terminated;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct SecurityAttributes
    {
        public int Length;
        public IntPtr Descriptor;
        public int Inherit;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Startup
    {
        public int Size;
        public IntPtr Reserved, Desktop, Title;
        public int X, Y, Width, Height, CharsX, CharsY, Fill, Flags;
        public short Show, ReservedByteCount;
        public IntPtr ReservedBytes, Input, Output, Error, Attributes;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct ProcessInfo
    {
        public IntPtr Process, Thread;
        public uint ProcessId, ThreadId;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    private static extern SafeFileHandle CreateJobObjectW(IntPtr security, string name);
    [DllImport("kernel32.dll")]
    private static extern bool SetInformationJobObject(SafeFileHandle job, int kind, ref ExtendedLimits limits, int size);
    [DllImport("kernel32.dll")]
    private static extern bool QueryInformationJobObject(SafeFileHandle job, int kind, out Accounting info, int size, IntPtr returned);
    [DllImport("kernel32.dll")]
    private static extern bool TerminateJobObject(SafeFileHandle job, uint code);
    [DllImport("kernel32.dll")]
    private static extern bool IsProcessInJob(SafeFileHandle process, SafeFileHandle job, out bool inJob);
    [DllImport("kernel32.dll")]
    private static extern bool InitializeProcThreadAttributeList(IntPtr list, int count, uint flags, ref IntPtr size);
    [DllImport("kernel32.dll")]
    private static extern bool UpdateProcThreadAttribute(IntPtr list, uint flags, IntPtr key, IntPtr value,
        UIntPtr size, IntPtr previous, IntPtr resultSize);
    [DllImport("kernel32.dll")]
    private static extern void DeleteProcThreadAttributeList(IntPtr list);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    private static extern bool CreateProcessW(string application, StringBuilder arguments, IntPtr processSecurity,
        IntPtr threadSecurity, bool inherit, uint flags, IntPtr environment, string directory, ref Startup startup,
        out ProcessInfo process);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    private static extern SafeFileHandle CreateFileW(string path, uint access, uint share, ref SecurityAttributes security,
        uint disposition, uint flags, IntPtr template);
    [DllImport("kernel32.dll")]
    private static extern bool SetFileInformationByHandle(SafeFileHandle handle, int kind, ref byte info, uint size);
    [DllImport("kernel32.dll")]
    private static extern uint ResumeThread(SafeFileHandle thread);
    [DllImport("kernel32.dll")]
    private static extern uint WaitForSingleObject(SafeFileHandle handle, uint milliseconds);
    [DllImport("kernel32.dll")]
    private static extern bool GetExitCodeProcess(SafeFileHandle handle, out uint code);

    public sealed class Result
    {
        public string Stage = "startup";
        public bool ProcessExited, TreeEmpty, ForcedStop;
        public uint ExitCode;
        public byte[] Output, Error;
    }

    public static SafeFileHandle Acquire(string path)
    {
        var security = new SecurityAttributes { Length = Marshal.SizeOf<SecurityAttributes>() };
        // CREATE_NEW + DELETE 权限 + 独占。文件仍在时无法把原句柄替换为另一轮锁。
        var handle = CreateFileW(path, 0x80010000, 0, ref security, 1, 0x80, IntPtr.Zero);
        if (handle.IsInvalid) { handle.Dispose(); throw new IOException("lock_unavailable"); }
        return handle;
    }

    public static bool Release(SafeFileHandle handle)
    {
        byte delete = 1;
        // 原持有句柄设删除标记，关闭生效。取消或缺证路径只关闭句柄。
        var marked = SetFileInformationByHandle(handle, 4, ref delete, 1);
        handle.Dispose();
        return marked;
    }

    public static int Decision(bool cancelled, long elapsedMs, long limitMs, bool outputExceeded,
        bool accountingVerified, bool parentExited, uint active, uint total)
    {
        if (cancelled || elapsedMs >= limitMs || outputExceeded || !accountingVerified) return -1;
        return parentExited && active == 0 && total != 0 ? 1 : 0;
    }

    public static Task<Result> Begin(string executable, string root, CancellationToken cancellation)
    {
        var timer = Stopwatch.StartNew();
        return Task.Run(() => Run(executable, root, cancellation, timer));
    }

    private static Result Run(string executable, string root, CancellationToken cancellation, Stopwatch timer)
    {
        const long executionLimitMs = 85000;
        const long recoveryLimitMs = 100000;
        var result = new Result();
        using var job = CreateJobObjectW(IntPtr.Zero, null);
        var limits = new ExtendedLimits { Basic = new BasicLimits { Flags = 0x2000 } }; // KILL_ON_JOB_CLOSE
        if (job.IsInvalid || !SetInformationJobObject(job, 9, ref limits, Marshal.SizeOf<ExtendedLimits>()))
            return result;

        string output = Path.Combine(root, "stdout.raw");
        string error = Path.Combine(root, "stderr.raw");
        try
        {
            if (cancellation.IsCancellationRequested) return result;
            var child = Start(job, executable, root, output, error);
            using var process = new SafeFileHandle(child.Process, true);
            using var thread = new SafeFileHandle(child.Thread, true);
            bool resumed = false;
            try
            {
                result.Stage = "containment";
                if (!IsProcessInJob(process, job, out bool member) || !member ||
                    cancellation.IsCancellationRequested || timer.ElapsedMilliseconds >= executionLimitMs ||
                    ResumeThread(thread) != 1)
                    return result;

                resumed = true;
                result.Stage = "wait";
                for (;;)
                {
                    var queried = QueryInformationJobObject(job, 1, out var accounting, Marshal.SizeOf<Accounting>(), IntPtr.Zero);
                    bool exited = WaitForSingleObject(process, 0) == 0;
                    bool tooBig = new FileInfo(output).Length > OutputLimit || new FileInfo(error).Length > OutputLimit;
                    int decision = Decision(cancellation.IsCancellationRequested, timer.ElapsedMilliseconds,
                        executionLimitMs, tooBig, queried, exited, accounting.Active, accounting.Total);
                    if (decision < 0)
                    {
                        result.Stage = cancellation.IsCancellationRequested ? "cancelled" :
                            tooBig ? "output_limit" : !queried ? "containment" : "timeout";
                        return result;
                    }
                    if (decision == 1)
                    {
                        result.ProcessExited = result.TreeEmpty = true;
                        break;
                    }
                    Thread.Sleep(25);
                }
                result.Stage = "output";
                if (!GetExitCodeProcess(process, out result.ExitCode)) return result;
                result.Output = ReadBounded(output);
                result.Error = ReadBounded(error);
                if (timer.ElapsedMilliseconds < executionLimitMs && !cancellation.IsCancellationRequested)
                    result.Stage = "complete";
                else
                    result.Stage = cancellation.IsCancellationRequested ? "cancelled" : "timeout";
                return result;
            }
            finally
            {
                if (!result.TreeEmpty)
                {
                    result.ForcedStop = true;
                    // 仅对本 Job 终止，持续检查计数，父进程退出不足以证明清退。
                    if (TerminateJobObject(job, 1))
                    {
                        while (timer.ElapsedMilliseconds < recoveryLimitMs)
                        {
                            result.ProcessExited = WaitForSingleObject(process, 0) == 0;
                            bool queried = QueryInformationJobObject(job, 1, out var data, Marshal.SizeOf<Accounting>(), IntPtr.Zero);
                            if (result.ProcessExited && queried && data.Active == 0 && data.Total != 0)
                            {
                                result.TreeEmpty = true;
                                break;
                            }
                            Thread.Sleep(25);
                        }
                    }
                    if (!resumed && result.Stage == "wait") result.Stage = "containment";
                }
            }
        }
        catch
        {
            // 任何路径都不输出 Win32 异常、原始流、窗口或进程身份。
            return result;
        }
    }

    private static SafeFileHandle OpenStream(string path, uint access, uint disposition)
    {
        var security = new SecurityAttributes { Length = Marshal.SizeOf<SecurityAttributes>(), Inherit = 1 };
        var handle = CreateFileW(path, access, 3, ref security, disposition, 0x80, IntPtr.Zero);
        if (handle.IsInvalid) { handle.Dispose(); throw new IOException("stream_open"); }
        return handle;
    }

    private static ProcessInfo Start(SafeFileHandle job, string executable, string root, string output, string error)
    {
        using var input = OpenStream("NUL", 0x80000000, 3);
        using var stdout = OpenStream(output, 0x40000000, 1);
        using var stderr = OpenStream(error, 0x40000000, 1);
        IntPtr size = IntPtr.Zero;
        InitializeProcThreadAttributeList(IntPtr.Zero, 2, 0, ref size);
        if (size == IntPtr.Zero) throw new IOException("attribute_size");
        IntPtr list = Marshal.AllocHGlobal(size);
        IntPtr handleList = IntPtr.Zero, jobList = IntPtr.Zero, env = IntPtr.Zero;
        bool initialized = false;
        try
        {
            if (!InitializeProcThreadAttributeList(list, 2, 0, ref size)) throw new IOException("attributes");
            initialized = true;
            var handles = new[] { input.DangerousGetHandle(), stdout.DangerousGetHandle(), stderr.DangerousGetHandle() };
            handleList = Marshal.AllocHGlobal(IntPtr.Size * handles.Length);
            jobList = Marshal.AllocHGlobal(IntPtr.Size);
            Marshal.Copy(handles, 0, handleList, handles.Length);
            Marshal.WriteIntPtr(jobList, job.DangerousGetHandle());
            // JOB_LIST 在进程创建时赋予归属，HANDLE_LIST 仅传三条标准流。
            if (!UpdateProcThreadAttribute(list, 0, new IntPtr(0x20002), handleList,
                    (UIntPtr)(IntPtr.Size * handles.Length), IntPtr.Zero, IntPtr.Zero) ||
                !UpdateProcThreadAttribute(list, 0, new IntPtr(0x2000d), jobList,
                    (UIntPtr)IntPtr.Size, IntPtr.Zero, IntPtr.Zero))
                throw new IOException("attributes");

            var startup = new Startup
            {
                Size = Marshal.SizeOf<Startup>(),
                Flags = 0x100,
                Input = handles[0], Output = handles[1], Error = handles[2], Attributes = list
            };
            env = Marshal.StringToHGlobalUni(
                "ADAPTIVE_WM_ENABLE_AUTO_FIT_DEV=0\0APPDATA=" + root + "\0GITHUB_ACTIONS=true\0LOCALAPPDATA=" + root +
                "\0RUNNER_ENVIRONMENT=github-hosted\0SystemRoot=" + Environment.GetEnvironmentVariable("SystemRoot") +
                "\0TEMP=" + root + "\0TMP=" + root + "\0WEBVIEW2_USER_DATA_FOLDER=" + root + "\0");
            var command = new StringBuilder("\"" + executable + "\" --auto --hosted --observe-contrast");
            const uint Flags = 0x08000000 | 0x00080000 | 0x00000400 | 0x00000004;
            if (!CreateProcessW(executable, command, IntPtr.Zero, IntPtr.Zero, true, Flags, env, root, ref startup, out var child))
                throw new IOException("process_start");
            return child;
        }
        finally
        {
            if (initialized) DeleteProcThreadAttributeList(list);
            Marshal.FreeHGlobal(env);
            Marshal.FreeHGlobal(jobList);
            Marshal.FreeHGlobal(handleList);
            Marshal.FreeHGlobal(list);
        }
    }

    private static byte[] ReadBounded(string path)
    {
        using var stream = File.OpenRead(path);
        if (stream.Length > OutputLimit) throw new IOException("output_size");
        using var data = new MemoryStream();
        var buffer = new byte[1024];
        int count;
        while ((count = stream.Read(buffer, 0, buffer.Length)) != 0)
        {
            if (data.Length + count > OutputLimit) throw new IOException("output_size");
            data.Write(buffer, 0, count);
        }
        return data.ToArray();
    }
}
